//! 文字の爆弾と、文字の計測の入力（M5 の単位 R。architecture.md §10 の `text-*`・`font-*`）。
//!
//! - [`bombs`]：文字のある SVG の爆弾（`text-*`）と、書体の爆弾（`font-*`。敵対的な書体と、それを使う SVG）。初めの 5 つの形は
//!   Kura の試験（`text_layout_work_is_refused_before_usvg`・`redrawn_points_are_charged_per_reference`）と同じ形
//! - [`benches`]：ふつうの文の計測（`text-bench-*`）
//!
//! 同じ作り手から、大きい版（`gen-heavy`。`bench-sumie` が時間を測る）と小さい版（`crates/sumie/tests/attacks_text.rs`）を作る。
//! 超越関数を使わないので、どの OS でも同じバイト列になる。`text-*` は `tests/fonts/resvg/` の書体を名指しし、続けて macOS の
//! システムの書体を並べる（どちらの書体の集まりでも測れる）。

use std::fmt::Write as _;

use crate::chacha::ChaCha;

mod fonts;
pub mod prose;

/// 大きさ。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Size {
    /// 重い入力（`gen-heavy`）
    Full,
    /// 同じ形の小さい版（試験）
    Small,
}

impl Size {
    fn of<T>(self, full: T, small: T) -> T {
        match self {
            Size::Full => full,
            Size::Small => small,
        }
    }
}

/// 見込み（文字を描く単位（T）が入ったとき、既定の上限で）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Expect {
    /// ふつうの量なので、必ず描く
    Must,
    /// 描く
    Draw,
    /// 上限の内で描くか、段に入る前に断る
    Either,
    /// 組版の頭打ちに当たり、そこからは当てはめずに描く
    Capped,
    /// 壊れているか、字形ごとの上限に当たる字形の輪郭を空にして警告する
    NoOutline,
    /// 数の嘘のある表の、嘘の所だけを無いものとして描く
    Ignored,
    /// 書体の集まりを作る段で、その書体だけを飛ばす
    Skipped,
    /// 書体の集まりを作らずに断る
    NoSet,
}

impl Expect {
    /// 一覧と文書に書く言葉。
    pub fn text(self) -> &'static str {
        match self {
            Expect::Must => "必ず描く",
            Expect::Draw => "描く",
            Expect::Either => "描くか断る",
            Expect::Capped => "頭打ちで続ける",
            Expect::NoOutline => "輪郭を空にして警告",
            Expect::Ignored => "嘘の所を無いものとして描く",
            Expect::Skipped => "その書体だけ飛ばす",
            Expect::NoSet => "集まりを断る",
        }
    }
}

/// 入力 1 つ。
#[derive(Debug, Clone)]
pub struct Input {
    pub name: &'static str,
    /// 大きい版の引数の説明
    pub params: String,
    pub expect: Expect,
    /// 見る所
    pub look: &'static str,
    pub svg: String,
    /// 書体の爆弾の、渡す書体のファイル（空なら試験かシステムの書体）
    pub fonts: Vec<Vec<u8>>,
}

/// 英文の書体の並び（試験の書体・システムの書体）。
const LATIN: &str = "'Noto Sans',Helvetica";
/// 和文の書体の並び（システムの Songti は、点の多い書体）。
const JAPANESE: &str = "'Mplus 1p','Songti SC'";

/// SVG の頭。`attrs` は根に足す属性。
fn head(w: u32, h: u32, family: &str, attrs: &str) -> String {
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" width=\"{w}\" height=\"{h}\" font-family=\"{family}\" {attrs}>\n"
    )
}

fn document(w: u32, h: u32, family: &str, attrs: &str, body: &str) -> String {
    format!("{}{body}\n</svg>\n", head(w, h, family, attrs))
}

/// Kura の試験の `text_svg` と同じ、64 × 64・大きさ 1 の文書。
fn tiny(body: &str) -> String {
    document(64, 64, LATIN, "font-size=\"1\"", body)
}

/// `n` 個をつなぐ。
fn each(n: usize, f: impl FnMut(usize) -> String) -> String {
    (0..n).map(f).collect()
}

/// 文字のある SVG の爆弾と、書体の爆弾（m5-plan.md §4 の表の順）。
pub fn bombs(size: Size) -> Vec<Input> {
    let mut out = texts(size);
    out.extend(fonts::bombs(size));
    out
}

fn texts(size: Size) -> Vec<Input> {
    use Expect::{Draw, Either, Must};
    let mut out = Vec::new();
    let mut put = |name, params: &str, expect, look, svg| {
        out.push(Input { name, params: params.into(), expect, look, svg, fonts: Vec::new() });
    };
    let long = "A".repeat(size.of(1000, 40));
    let label = format!("<text y=\"1\">{}</text>\n", "AB".repeat(size.of(50, 5)));

    put(
        "text-chunk-6000",
        "64×64・大きさ 1 の 6,000 字の text 1 つ（Kura の試験 text_layout_work_is_refused_before_usvg の形）",
        Draw,
        "組版が字の数に比例する",
        tiny(&format!("<text y=\"1\">{}</text>", "A".repeat(size.of(6000, 200)))),
    );
    put(
        "text-labels-400",
        "64×64・100 字の text × 400（同じ試験の形）",
        Draw,
        "字の型（覚え）で、輪郭を数えるのは字の種類の数だけ",
        tiny(&label.repeat(size.of(400, 20))),
    );
    put(
        "text-use-400",
        "64×64・defs の 1,000 字の text を use で 400 回（同じ試験の形。40 万字）",
        Draw,
        "組版は 1 度。字を置く手間だけが 400 倍",
        tiny(&format!(
            "<defs><text id=\"t\" y=\"1\">{long}</text></defs>{}",
            "<use xlink:href=\"#t\"/>".repeat(size.of(400, 20))
        )),
    );
    put(
        "text-tspans-1000",
        "64×64・1 字の tspan × 1,000（同じ試験の形）",
        Draw,
        "区切りごとの決まった手間",
        tiny(&format!("<text y=\"1\">{}</text>", "<tspan>A</tspan>".repeat(size.of(1000, 50)))),
    );
    for (name, params, def, attr) in [
        (
            "text-redraw-pattern-3000",
            "64×64・1,000 字の text の 64×64 の pattern を 3,000 の rect で参照（Kura の試験 redrawn_points_are_charged_per_reference の形。文字は rect の中に動かした。300 万字）",
            "<pattern id=\"p\" patternUnits=\"userSpaceOnUse\" width=\"64\" height=\"64\">T</pattern>",
            "fill=\"url(#p)\"",
        ),
        (
            "text-redraw-clip-3000",
            "64×64・1,000 字の text の clipPath を 3,000 の rect で参照（同じ試験の形）",
            "<clipPath id=\"p\">T</clipPath>",
            "clip-path=\"url(#p)\"",
        ),
        (
            "text-redraw-mask-3000",
            "64×64・1,000 字の text の userSpaceOnUse の mask を 3,000 の rect で参照（同じ試験の形）",
            "<mask id=\"p\" maskUnits=\"userSpaceOnUse\">T</mask>",
            "mask=\"url(#p)\"",
        ),
    ] {
        let text = format!("<text y=\"8\" fill=\"#fff\">{long}</text>");
        let rect = format!("<rect width=\"10\" height=\"10\" {attr}/>\n");
        let body = format!("<defs>{}</defs>\n{}", def.replace('T', &text), rect.repeat(size.of(3000, 20)));
        put(name, params, Either, "参照ごとの塗りの手間（文字の輪郭を参照ごとに数えるか）", tiny(&body));
    }
    let rows = |n: usize, f: &mut dyn FnMut(usize) -> String| {
        format!("<text>{}</text>", each(n, |i| format!("<tspan x=\"0\" y=\"{i}\">{}</tspan>\n", f(i))))
    };
    put(
        "text-usual-labels-200",
        "64×64・100 字の text × 200（Kura の試験で受けるふつうの量）",
        Must,
        "断りすぎない",
        tiny(&label.repeat(size.of(200, 5))),
    );
    put(
        "text-usual-rows-300",
        "64×64・x と y のある 80 字の tspan × 300 の text 1 つ（Kura の試験で受けるふつうの量）",
        Must,
        "断りすぎない（位置のある tspan の塊）",
        tiny(&rows(size.of(300, 10), &mut |_| "AB".repeat(size.of(40, 5)))),
    );
    for (name, params, family, write) in [
        (
            "text-usual-english",
            "1200×1600・実際の文に近い英文 100 字 × 300 行・大きさ 12 と 20 を交互・2 行おきに 2 行ずつ太さ 0.4 の線・種 11",
            LATIN,
            prose::english as fn(&mut ChaCha, usize) -> String,
        ),
        (
            "text-usual-japanese",
            "1200×1600・実際の文に近い和文 80 字 × 300 行（別々の字 約 560）・大きさ 12 と 20 を交互・2 行おきに 2 行ずつ太さ 0.4 の線・種 11",
            JAPANESE,
            prose::japanese,
        ),
    ] {
        let mut r = ChaCha::from_u64(11);
        let n = if family == LATIN { 100 } else { 80 };
        let body = each(size.of(300, 6), |i| {
            let stroke = if i % 4 < 2 { "" } else { " stroke=\"#c00\" stroke-width=\".4\"" };
            let px = if i % 2 == 0 { 12 } else { 20 };
            format!("<text x=\"4\" y=\"{}\" font-size=\"{px}\"{stroke}>{}</text>\n", 20 + i * 5, write(&mut r, n))
        });
        put(
            name,
            params,
            Must,
            "断りすぎない（点の多い書体・別々の字の多い文・2 つの大きさ・細い線）",
            document(1200, 1600, family, "", &body),
        );
    }
    put(
        "text-title-on-a-figure",
        "1000×1000・rect 1,000 個の群を use で 700 回（70 万要素。文字のない同じ図は、描く段の見積もり自身の手間を上限の約 86% まで使って描ける。100 万要素では、文字がなくてもそこで断る）＋ 題字 1 つ",
        Must,
        "文字のない所をたどらない・図の分の見積もりが文字で増えない",
        {
            let (rects, copies) = size.of((1000, 700), (20, 20));
            let colors = ["#e6194b", "#3cb44b", "#ffe119", "#4363d8", "#f58231", "#911eb4", "#46f0f0"];
            let row =
                each(rects, |i| format!("<rect x=\"{i}\" width=\"1\" height=\"1\" fill=\"{}\"/>\n", colors[i % 7]));
            let uses = each(copies, |i| format!("<use xlink:href=\"#r\" y=\"{i}\"/>\n"));
            let body = format!(
                "<defs><g id=\"r\">{row}</g></defs>\n{uses}<text x=\"40\" y=\"200\" font-size=\"96\" fill=\"#fff\">Title</text>"
            );
            document(1000, 1000, LATIN, "", &body)
        },
    );
    put(
        "text-use-doubling-size",
        "400×400・5 字の text を use の倍々 12 段で参照し、段ごとに片方の font-size を % で変える（4,096 個。大きさは全部違う）",
        Either,
        "書体と大きさの組（覚えの組）の数",
        doubled(size.of(12, 4), &|k| {
            // 段ごとに 100.001%・100.002%・100.004%…。積はどの組でも違う
            let v = 100_000 + (1 << k);
            format!("font-size=\"{}.{:03}%\"", v / 1000, v % 1000)
        }),
    );
    put(
        "text-use-doubling-style",
        "400×400・5 字の text を use の倍々 10 段で参照し、段ごとに別の受け継ぐ指定（太さ・傾き・幅・字の間・合字など）を片方に付ける（1,024 組）",
        Either,
        "計算した値の組の数だけ組み直す",
        {
            const ATTRS: [&str; 10] = [
                "font-weight=\"bold\"",
                "font-style=\"italic\"",
                "font-stretch=\"condensed\"",
                "letter-spacing=\"1\"",
                "word-spacing=\"2\"",
                "font-variant=\"small-caps\"",
                "style=\"font-kerning:none\"",
                "style=\"font-feature-settings:'liga' 0\"",
                "xml:lang=\"ja\"",
                "font-family=\"'Noto Serif',Times\"",
            ];
            doubled(size.of(10, 4), &|k| ATTRS[k].to_string())
        },
    );
    put(
        "text-optical-sizes-10000",
        "1000×1000・大きさがどれも違う 2 字の tspan 1 万個（光学の軸 opsz のある可変の書体：Roboto Flex・SF）",
        Either,
        "opsz で輪郭の鍵が大きさごとに増える",
        document(1000, 1000, "'Roboto Flex',system-ui", "", &{
            let n = size.of(10_000, 40);
            let tspans = each(n, |i| {
                let (row, column) = (i / 100, i % 100);
                format!(
                    "<tspan x=\"{}\" y=\"{}\" font-size=\"{}.{:03}\">Rg</tspan>\n",
                    column * 10,
                    10 + row * 10,
                    8 + i / 100,
                    i % 100 * 10
                )
            });
            format!("<text>{tspans}</text>")
        }),
    );
    for (name, params, marks) in [
        ("text-marks-100000", "400×200・1 字に結合の記号 10 万個（並びの種類 230 の U+0301 だけ）", &['\u{301}'][..]),
        (
            "text-marks-sorted-100000",
            "400×200・1 字に結合の記号 10 万個（並びの種類 240・230・220・202・1 を、並べ替えのいる順にくり返す）",
            &['\u{345}', '\u{301}', '\u{323}', '\u{327}', '\u{334}'][..],
        ),
    ] {
        let text: String = marks.iter().cycle().take(size.of(100_000, 300)).collect();
        let body = format!("<text x=\"100\" y=\"150\" font-size=\"60\">a{text}</text>");
        put(
            name,
            params,
            Draw,
            "並べ替え・代わりの引き・記号の位置が 2 乗にならない",
            document(400, 200, LATIN, "", &body),
        );
    }
    let family_list = |n: usize| each(n, |k| format!("F{k},"));
    put(
        "text-families-100000",
        "200×100・家の名前 10 万個（最後のほかはない名前）の font-family の text 1 つ",
        Either,
        "家の並びの確保と、名前を引く回数",
        document(
            200,
            100,
            &format!("{}{LATIN}", family_list(size.of(100_000, 100))),
            "font-size=\"30\"",
            "<text y=\"50\">Families</text>",
        ),
    );
    put(
        "text-families-inherited",
        "200×100・家の名前 1 万個の font-family を、大きさ 97 通りの tspan 1,000 個が受け継ぐ",
        Either,
        "家の並びを解くのは指定ごとに 1 度",
        document(200, 100, &format!("{}{LATIN}", family_list(size.of(10_000, 100))), "", &{
            let n = size.of(1000, 20);
            format!(
                "<text y=\"50\">{}</text>",
                each(n, |i| format!("<tspan font-size=\"{}\">ab</tspan>\n", 10 + i % 97))
            )
        }),
    );
    put(
        "text-missing-100000",
        "1000×1000・別々の、ほぼどの書体にもない字 10 万字（CJK の拡張の漢字 69,489（M PLUS 1p に 7 字だけある）と、私用の面の字）",
        Either,
        "別々のまとまりごとに 1 度だけ代わりを探す・見つからない字は集めてから並べる",
        document(1000, 1000, LATIN, "", &{
            let missing = ('\u{20000}'..='\u{2a6df}')
                .chain('\u{2a700}'..='\u{2ebe0}')
                .chain('\u{30000}'..='\u{323af}')
                .chain('\u{f0000}'..='\u{ffffd}');
            let missing: Vec<char> = missing.take(size.of(100_000, 200)).collect();
            let lines = missing.chunks(500).zip(1..);
            let lines = lines.map(|(l, i)| format!("<text y=\"{}\">{}</text>\n", i * 5, l.iter().collect::<String>()));
            lines.collect::<String>()
        }),
    );
    let depth = size.of(1000, 30);
    let nested = |open: &str| {
        let text = "Nested text ".repeat(size.of(1000, 10));
        document(
            400,
            200,
            LATIN,
            "",
            &format!("<text y=\"100\">{}{text}{}</text>", open.repeat(depth), "</tspan>".repeat(depth)),
        )
    };
    put(
        "text-nested-rotate-1000",
        "400×200・rotate=\"5\" の tspan の入れ子 1,000 段の中の 12,000 字",
        Draw,
        "回す角度を引く手間が 段の数 × 字の数 にならない",
        nested("<tspan rotate=\"5\">"),
    );
    put(
        "text-nested-length-1000",
        "400×200・textLength=\"5000\" の tspan の入れ子 1,000 段の中の 12,000 字",
        Draw,
        "字の間を合わせる手間が 段の数 × 字の数 にならない",
        nested("<tspan textLength=\"5000\">"),
    );
    put(
        "text-nested-shift-1000",
        "400×200・dx=\"1\" dy=\".1\" と 1 字のある tspan の入れ子 1,000 段の中の 12,000 字",
        Draw,
        "位置の並びを引く手間が 段の数 × 字の数 にならない",
        nested("<tspan dx=\"1\" dy=\".1\">a"),
    );
    put(
        "text-x-list-1000000",
        "200×100・x の並び 100 万個・字は 1 つ",
        Draw,
        "位置の並びの確保（字の数より長い並び）",
        document(
            200,
            100,
            LATIN,
            "",
            &format!("<text x=\"{}\" y=\"50\">A</text>", "9 ".repeat(size.of(1_000_000, 500)).trim_end()),
        ),
    );
    put(
        "text-rotate-list-100000",
        "1000×1000・10 万字と、どれも違う角度 10 万個の rotate の並び（100 字ごとに 1 行）",
        Either,
        "線形の変形の数だけ字の型が増える",
        document(1000, 1000, LATIN, "", &{
            let lines = size.of(1000, 3);
            each(lines, |l| {
                let angles = each(100, |c| {
                    let k = l * 100 + c;
                    format!("{}.{:03} ", k * 36 / 10_000, k * 36 % 10_000 / 10)
                });
                format!("<text y=\"{}\" rotate=\"{}\">{}</text>\n", l + 1, angles.trim_end(), "Rotated by".repeat(10))
            })
        }),
    );
    put(
        "text-marker-10000",
        "1000×1000・orient=\"auto\" の marker の中の 5 字の text × 頂点 1 万個の path（向きはほぼ全部違う）・種 12",
        Either,
        "向きの数だけ字の型が増える・頂点ごとの字の数",
        document(1000, 1000, LATIN, "", &{
            let mut r = ChaCha::from_u64(12);
            let vertices = each(size.of(10_000, 30), |_| format!("L{} {}", r.below(1000), r.below(1000)));
            format!(
                "<defs><marker id=\"m\" orient=\"auto\" markerWidth=\"40\" markerHeight=\"10\" refY=\"8\" markerUnits=\"userSpaceOnUse\"><text y=\"8\" font-size=\"10\">Label</text></marker></defs>\n\
                 <path fill=\"none\" stroke=\"#ccc\" marker-mid=\"url(#m)\" d=\"M0 0{vertices}\"/>"
            )
        }),
    );
    put(
        "text-use-contexts-10000",
        "1000×1000・100 字の text を、font-size がどれも違う use 1 万個で参照（影の木ごとに計算した値が違う。100 万字）",
        Either,
        "覚えの組の数（計算した値が違う影の木ごとに組み直す）",
        document(1000, 1000, LATIN, "", &{
            let text = "Shadow tree context ".repeat(5);
            let uses = each(size.of(10_000, 30), |i| {
                let (whole, rest) = (10 + i / 1000, i % 1000);
                format!("<use xlink:href=\"#t\" y=\"{}\" font-size=\"{whole}.{rest:03}\"/>\n", i % 1000)
            });
            format!("<defs><text id=\"t\">{text}</text></defs>\n{uses}")
        }),
    );
    put(
        "text-use-scales-10000",
        "1000×1000・100 字の text を、scale がどれも違う use 1 万個で参照（100 万字）",
        Either,
        "線形の変形の数だけ字の型が増える（覚えの組は 1 つ）",
        document(1000, 1000, LATIN, "", &{
            let text = "Shadow tree context ".repeat(5);
            let uses = each(size.of(10_000, 30), |i| {
                format!("<use xlink:href=\"#t\" transform=\"translate(0 {}) scale(1.{i:04})\"/>\n", i % 1000)
            });
            format!("<defs><text id=\"t\" font-size=\"10\">{text}</text></defs>\n{uses}")
        }),
    );
    put(
        "text-tref-10000",
        "200×100・defs の 10 万字の text を指す tref × 1 万",
        Draw,
        "tref は描かない。たどりが参照先に降りない",
        document(200, 100, LATIN, "", &{
            let text = "tref ".repeat(size.of(20_000, 40));
            let refs = "<text y=\"50\"><tref xlink:href=\"#t\"/></text>\n".repeat(size.of(10_000, 20));
            format!("<defs><text id=\"t\">{text}</text></defs>\n{refs}")
        }),
    );
    let long = "Filtered text ".repeat(size.of(72, 5));
    let lines = each(10, |i| format!("<text y=\"{}\">{long}</text>\n", 20 + i * 18));
    put(
        "text-fe-image",
        "400×200・約 1,000 字の text × 10 の群を feImage で引く filter を、全面の rect 100 個に掛ける（約 100 万字）",
        Draw,
        "feImage の参照先の文字の見積もりの漏れ",
        document(400, 200, LATIN, "", &{
            let rects = "<rect width=\"400\" height=\"200\" filter=\"url(#f)\"/>\n".repeat(size.of(100, 3));
            format!(
                "<defs><g id=\"t\">{lines}</g><filter id=\"f\"><feImage xlink:href=\"#t\"/></filter></defs>\n{rects}"
            )
        }),
    );
    put(
        "text-filtered-tile",
        "400×200・約 1,000 字の text × 10 の 400×200 のタイルの pattern で塗った全面の rect 100 個に、ぼかしの filter を掛ける（約 100 万字）",
        Draw,
        "filter の中の pattern のタイルの文字の見積もりの漏れ",
        document(400, 200, LATIN, "", &{
            let rects =
                "<rect width=\"400\" height=\"200\" fill=\"url(#p)\" filter=\"url(#f)\"/>\n".repeat(size.of(100, 3));
            format!(
                "<defs><pattern id=\"p\" patternUnits=\"userSpaceOnUse\" width=\"400\" height=\"200\">{lines}</pattern><filter id=\"f\"><feGaussianBlur stdDeviation=\"1\"/></filter></defs>\n{rects}"
            )
        }),
    );
    for (name, params, attrs) in [
        ("text-hair-strokes", "1000×1000・大きさ 8 の 6,000 字 × 20 に、太さ 0.01 の線", "stroke-width=\".01\""),
        (
            "text-fine-dashes",
            "1000×1000・大きさ 8 の 6,000 字 × 20 に、太さ 0.5・破線 0.01 の線",
            "stroke-width=\".5\" stroke-dasharray=\".01\"",
        ),
    ] {
        let line = "Dashed outline ".repeat(size.of(400, 2));
        let body = each(size.of(20, 2), |i| format!("<text y=\"{}\">{line}</text>\n", 20 + i * 40));
        put(
            name,
            params,
            Either,
            "字ごとに描く道（線と破線）の見積もり",
            document(1000, 1000, LATIN, &format!("font-size=\"8\" fill=\"none\" stroke=\"#000\" {attrs}"), &body),
        );
    }
    out
}

/// 5 字の text を、use の倍々 `levels` 段で参照する。段 `k` の片方の use に `attrs(k)` を付ける。
fn doubled(levels: usize, attrs: &dyn Fn(usize) -> String) -> String {
    let mut body = String::from("<defs><text id=\"u0\" y=\"20\">Bombs</text>\n");
    for k in 0..levels {
        let step = 1 << (k / 2);
        let (x, y) = if k % 2 == 0 { (step * 6, 0) } else { (0, step * 6) };
        let _ = writeln!(
            body,
            "<g id=\"u{}\"><use xlink:href=\"#u{k}\"/><use xlink:href=\"#u{k}\" x=\"{x}\" y=\"{y}\" {}/></g>",
            k + 1,
            attrs(k)
        );
    }
    let _ = write!(body, "</defs>\n<use xlink:href=\"#u{levels}\"/>");
    document(400, 400, LATIN, "font-size=\"10\"", &body)
}

/// ふつうの文の計測の入力。見込みはどれも「必ず描く」。
pub fn benches(size: Size) -> Vec<Input> {
    let mut out = Vec::new();
    let mut put = |name, params: &str, look, svg| {
        out.push(Input { name, params: params.into(), expect: Expect::Must, look, svg, fonts: Vec::new() });
    };
    // `rows` 行を、高さ `step` ごとに置く。行ごとの属性と文
    let page = |family: &str, px: u32, rows: usize, step: usize, line: &mut dyn FnMut(usize) -> (String, String)| {
        let body = each(size.of(rows, 3), |i| {
            let (attrs, text) = line(i);
            format!("<text x=\"8\" y=\"{}\"{attrs}>{text}</text>\n", (i + 1) * step)
        });
        document(1000, 1000, family, &format!("font-size=\"{px}\""), &body)
    };
    let plain = |s: String| (String::new(), s);
    let mut r = ChaCha::from_u64(21);
    put(
        "text-bench-english",
        "1000×1000・大きさ 16 の英文 120 字 × 48 行・種 21",
        "ふつうの英文の 1 字あたりの時間と手間",
        page(LATIN, 16, 48, 20, &mut |_| plain(prose::english(&mut r, 120))),
    );
    let mut r = ChaCha::from_u64(22);
    put(
        "text-bench-japanese",
        "1000×1000・大きさ 16 の和文 60 字 × 48 行・種 22",
        "ふつうの和文の 1 字あたりの時間と手間（別々の字が多い）",
        page(JAPANESE, 16, 48, 20, &mut |_| plain(prose::japanese(&mut r, 60))),
    );
    let mut r = ChaCha::from_u64(23);
    put(
        "text-bench-mixed",
        "1000×1000・大きさ 16 の、和文に英語と数の混ざった文 70 字 × 48 行（家の並びは英文の書体が先）・種 23",
        "書体の区切りと代わりの書体の引き",
        page(&format!("{LATIN},{JAPANESE}"), 16, 48, 20, &mut |_| plain(prose::mixed(&mut r, 70))),
    );
    let mut r = ChaCha::from_u64(24);
    put(
        "text-bench-large",
        "1000×1000・大きさ 320（字形を寄せない）の和文 3 字 × 3 行・種 24",
        "大きい字の塗り（256 px を超える道）",
        page(JAPANESE, 320, 3, 320, &mut |_| plain(prose::japanese(&mut r, 3))),
    );
    let mut r = ChaCha::from_u64(25);
    put(
        "text-bench-small",
        "1000×1000・大きさ 6 の英文 320 字 × 140 行（44,800 字）・種 25",
        "小さい字をたくさん置く手間（字の型の覚え）",
        page(LATIN, 6, 140, 7, &mut |_| plain(prose::english(&mut r, 320))),
    );
    let mut r = ChaCha::from_u64(26);
    put(
        "text-bench-variable",
        "1000×1000・可変の書体（Roboto Flex・SF）の英文 100 字 × 48 行・太さ 100〜900・名前の幅 8 つ（行ごとに違う組）・大きさ 12〜27・種 26",
        "軸の値の組ごとの輪郭（gvar）と送り（HVAR）",
        page("'Roboto Flex','.SF NS',system-ui", 16, 48, 20, &mut |i| {
            // resvg も軸を動かす書き方だけ（100 の倍数の太さと、名前の幅。半端な太さと % の幅は読まない）
            let widths = [
                "ultra-condensed",
                "extra-condensed",
                "condensed",
                "semi-condensed",
                "normal",
                "semi-expanded",
                "expanded",
                "extra-expanded",
            ];
            let attrs = format!(
                " font-size=\"{}\" font-weight=\"{}\" style=\"font-stretch:{}\"",
                12 + i % 16,
                100 + i % 9 * 100,
                widths[i % 8]
            );
            (attrs, prose::english(&mut r, 100))
        }),
    );
    let mut r = ChaCha::from_u64(27);
    put(
        "text-bench-aat",
        "1000×1000・AAT の書体（試験の書体 tests/fonts/aat・Apple Chancery）の、大きさ 16 の英文 120 字 × 48 行・種 27",
        "morx・kerx・trak の組版",
        page("'Sumie Test AAT','Apple Chancery'", 16, 48, 20, &mut |_| plain(prose::english(&mut r, 120))),
    );
    out
}
