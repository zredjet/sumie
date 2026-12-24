//! 文字の爆弾と、文字の計測の入力（M5 の単位 R。architecture.md §10 の `text-*`・`font-*`）。
//!
//! - [`bombs`]：文字のある SVG の爆弾（`text-*`）と、書体の爆弾（`font-*`。敵対的な書体と、それを使う SVG）。初めの 5 つの形は
//!   Kura の試験（`text_layout_work_is_refused_before_usvg`・`redrawn_points_are_charged_per_reference`）と同じ形
//! - [`benches`]：ふつうの文の計測（`text-bench-*`）
//!
//! 同じ作り手から、大きい版（`gen-heavy`。`bench-sumie` が時間を測る）と小さい版（`crates/sumie/tests/attacks_text.rs`）を作る。
//! 超越関数を使わないので、どの OS でも同じバイト列になる。`text-*` は `tests/fonts/resvg/` の書体を名指しし、続けて macOS の
//! システムの書体を並べる（どちらの書体の集まりでも測れる）。
//!
//! **爆弾が「通った」ことを、まだ安全の根拠にしない。** 文字を描くコードがない所で作ったので、狙いの所を本当に突くかは確かめきれて
//! いない。爆弾ごとに、狙いの上限か払いを 1 つだけ壊した写しで試験が落ちることを見る（M5 の単位 R の後半の条件）。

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
    pub fn of<T>(self, full: T, small: T) -> T {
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
    /// 数の嘘のある表の、嘘の所を無いものとして描く（本物の行を巻き込んで引けなくなることもある。字は .notdef か、ほかの書体で描く）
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
        "組版が字の数に比例する。数えた手間で見る（字の数の 2 乗でも約 3,600 万で描ける。text-spaces-100000 なら断る）",
        tiny(&format!("<text y=\"1\">{}</text>", "A".repeat(size.of(6000, 200)))),
    );
    put(
        "text-labels-400",
        "64×64・100 字の text × 400（同じ試験の形）",
        Draw,
        "字の型（覚え）で、輪郭を数えるのは字の種類の数だけ。数えた手間で見る（字ごとに数えても上限の約 60% で描ける。text-use-wide-400 なら断る）",
        tiny(&label.repeat(size.of(400, 20))),
    );
    let uses = "<use xlink:href=\"#t\"/>".repeat(size.of(400, 20));
    let used = format!("<defs><text id=\"t\" y=\"1\">{long}</text></defs>{uses}");
    put(
        "text-use-400",
        "64×64・defs の 1,000 字の text を use で 400 回（同じ試験の形。40 万字）",
        Draw,
        "組版は 1 度（use ごとに組み直すと、上限の約 190% で断る）。字を置く手間だけが 400 倍",
        tiny(&used),
    );
    put(
        "text-use-wide-400",
        "700×64・text-use-400 と同じ中身（1,000 字の全部が図の中に入る）",
        Draw,
        "字の型で、輪郭を数えるのは字の種類の数だけ（字ごとに数えると、上限の約 340% で断る。text-use-400 は図の中が約 100 字なので、字ごとに数えても約 36% で描ける）",
        document(700, 64, LATIN, "font-size=\"1\"", &used),
    );
    put(
        "text-tspans-1000",
        "64×64・1 字の tspan × 1,000（同じ試験の形）",
        Draw,
        "tspan ごとの塗りの区切りの決まった手間。組版の区切りは、値がどれも同じなので 1 つ（塗りの区切りとは別。ADR-227 (4)）。数えた手間で見る（全部を切っても上限の約 2% で描ける）",
        tiny(&format!("<text y=\"1\">{}</text>", "<tspan>A</tspan>".repeat(size.of(1000, 50)))),
    );
    for (name, params, def, attr) in [
        (
            "text-redraw-pattern-3000",
            "64×64・1,000 字の text の 64×64 の pattern を 3,000 の rect で参照（Kura の試験 redrawn_points_are_charged_per_reference の形。文字は rect の中に動かした。木を作る手間は参照ごと（300 万字）で、塗るタイルは 1 枚（1,000 字）を共有する）",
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
        put(
            name,
            params,
            Either,
            "参照ごとの塗りの手間（文字の輪郭を参照ごとに数えるか）。1 文を 1 つの path に替えると、木を作る手間だけで上限 2^31 の約 1.7〜3.5 倍になり、見積もりの段で断る。描けたら、数えた木の手間に参照の数が掛かっているかを見る",
            tiny(&body),
        );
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
            "1200×1600・実際の文に近い和文 80 字 × 300 行（別々の字 571）・大きさ 12 と 20 を交互・2 行おきに 2 行ずつ太さ 0.4 の線・種 11",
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
            "断りすぎない（別々の字の多い文・2 つの大きさ・細い線。点の多い書体の分は、システムの書体で見る：和文は、字ごとに輪郭を数えると M PLUS 1p では描け、Songti では断る）",
            document(1200, 1600, family, "", &body),
        );
    }
    let mut r = ChaCha::from_u64(13);
    let body = each(size.of(300, 6), |i| {
        let look = [
            " stroke=\"#fff\" stroke-width=\".5\"",
            " stroke=\"#c00\" stroke-width=\".3\"",
            " transform=\"scale(1.01)\" stroke=\"#fff\" stroke-width=\"2\"",
        ][i % 3];
        format!("<text x=\"4\" y=\"{}\"{look}>{}</text>\n", 20 + i * 5, prose::japanese(&mut r, 80))
    });
    put(
        "text-usual-looks",
        "1200×1600・実際の文に近い和文 80 字 × 300 行・線の太さか拡大の違う 3 つの見た目を 1 行ずつ交互・種 13",
        Must,
        "見た目が行ごとに替わっても、字の型を使い回す（直前の見た目の型だけを覚えると、同じ字の線を行ごとに作り直して、約 150 行から断る）",
        document(1200, 1600, JAPANESE, "font-size=\"12\"", &body),
    );
    let mut r = ChaCha::from_u64(17);
    let body = each(size.of(2000, 20), |i| {
        let (x, y) = (i * 37 % 1100, i * 53 % 850 + 20);
        let turn = f64::from(u32::try_from(i).unwrap_or(0)) * 0.17;
        let name = prose::english(&mut r, 14);
        format!("<text transform=\"translate({x} {y}) rotate({turn:.2})\">{name}</text>\n")
    });
    put(
        "text-usual-map",
        "1200×900・1 つずつ違う角度に回した、縁取りつきの英文 14 字の札 × 2,000（地図の地名の形）・種 17",
        Must,
        "字の型を札の間で使い回せない文書。型を作る手間は計画の段と同じなので、計画の段の上限で払う（見積もりの段の上限で払うと、約 1,800 枚から断る）",
        document(
            1200,
            900,
            LATIN,
            "font-size=\"11\" stroke=\"#fff\" stroke-width=\"2.5\" paint-order=\"stroke\"",
            &body,
        ),
    );
    let mut r = ChaCha::from_u64(19);
    let body = each(size.of(8000, 20), |i| {
        let (x, y) = (i * 37 % 1100, i * 53 % 850 + 20);
        let turn = f64::from(u32::try_from(i).unwrap_or(0)) * 0.043;
        let name = prose::japanese(&mut r, 5);
        format!("<text transform=\"translate({x} {y}) rotate({turn:.3})\">{name}</text>\n")
    });
    put(
        "text-usual-map-japanese",
        "1200×900・1 つずつ違う角度に回した、縁取りつきの和文 5 字の札 × 8,000（地図の地名の形）・種 19",
        Must,
        "同じ形の、輪郭の点の多い字。見積もりの段の上限で払うと、約 1,000 枚から断る",
        document(
            1200,
            900,
            JAPANESE,
            "font-size=\"11\" stroke=\"#fff\" stroke-width=\"2.5\" paint-order=\"stroke\"",
            &body,
        ),
    );
    put(
        "text-title-on-a-figure",
        "1000×700・rect 1,000 個の群を use で 1,000 回（100 万要素。下の 300 回は図の外。文字のない同じ図は、描く段の見積もり自身の手間を上限の約 87% まで使って描ける。高さ 1,000 では、文字がなくてもそこで断る）＋ 題字 1 つ",
        Must,
        "文字のない所をたどらない・図の分の見積もりが文字で増えない。数えた手間で見る（1 要素に約 268 単位までのたどりなら、あっても描ける）",
        {
            let (rects, copies) = size.of((1000, 1000), (20, 20));
            let colors = ["#e6194b", "#3cb44b", "#ffe119", "#4363d8", "#f58231", "#911eb4", "#46f0f0"];
            let row =
                each(rects, |i| format!("<rect x=\"{i}\" width=\"1\" height=\"1\" fill=\"{}\"/>\n", colors[i % 7]));
            let uses = each(copies, |i| format!("<use xlink:href=\"#r\" y=\"{i}\"/>\n"));
            let body = format!(
                "<defs><g id=\"r\">{row}</g></defs>\n{uses}<text x=\"40\" y=\"200\" font-size=\"96\" fill=\"#fff\">Title</text>"
            );
            document(1000, 700, LATIN, "", &body)
        },
    );
    put(
        "text-use-doubling-size",
        "400×400・5 字の text を use の倍々 12 段で参照し、段ごとに片方の font-size を % で変える（4,096 個。大きさは全部違う）",
        Either,
        "書体と大きさの組（覚えの組）の数（鍵は値をそのまま持つ。計画 §3.4。1/100 px に切った大きさを鍵にするなら 42 組だけ）。正しければ描けるはず（輪郭を数える手間が上限の約 45% の見積もり）。断ったら、鍵の数を見る（鍵の表に差し込みながら並べる誤りは、text-marker-10000 で見る）",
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
        "計算した値の組の数だけ組み直す。正しければ描けるはず（輪郭を数える手間が上限の約 11% の見積もり）。断ったら、鍵の数を見る（鍵の表に差し込みながら並べる誤りは、text-marker-10000 で見る）",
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
        "opsz で輪郭の鍵が大きさごとに増える（軸の範囲があるので、鍵は約 8,000）。Roboto Flex では、正しければ断るはず（座標の組ごとの用意と輪郭の読みで、木を作る前の見積もりだけで上限の約 1.2 倍）。描けたら、輪郭の鍵に座標が入っているかを見る。SF なら約 4 割で描ける",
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
        (
            "text-marks-missing-100000",
            "400×200・1 字に結合の記号 10 万個（U+0301 と、いちばん後ろに、主な書体にも代わりの書体にもない U+1DFA を 1 つ）",
            &['\u{301}'][..],
        ),
    ] {
        let mut text: String = marks.iter().cycle().take(size.of(100_000, 300)).collect();
        if name == "text-marks-missing-100000" {
            // 前の方にあると、書体ごとになめ直す作りでも、ない字で止まってすぐ次の書体へ移れる
            text.pop();
            text.push('\u{1dfa}');
        }
        let body = format!("<text x=\"100\" y=\"150\" font-size=\"60\">a{text}</text>");
        put(
            name,
            params,
            Draw,
            if name == "text-marks-missing-100000" {
                "まとまりの全部を持つ書体を探すときに、書体ごとに 10 万個をなめ直さない。試験の書体では、数えた手間で見る（選びは上限の約 17%。なめ直せば、18 書体でも約 5 割から 10 割）。システムの書体なら、なめ直せば断る"
            } else {
                "記号の位置（-sorted- では並べ替えも）が 2 乗にならない（正しければ、組版は上限の約 57%・-sorted- は約 66%。2 乗なら断る）"
            },
            document(400, 200, LATIN, "", &body),
        );
    }
    // 1 字ずつの text を、図の中に並べる
    let one_letter = |n: usize| each(n, |i| format!("<text x=\"{}\" y=\"{}\">a</text>\n", i % 40 * 5, 10 + i / 40));
    let family_list = |n: usize| each(n, |k| format!("F{k},"));
    put(
        "text-families-100000",
        "200×100・家の名前 10 万個（最後のほかはない名前）の font-family の text 1 つ",
        Either,
        "家の並びの確保と、名前を引く回数。数えた手間で見る（解くのが 1 度なら上限の約 11%。8 字で 8 回解き直しても約 85% で描ける）",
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
        "200×100・家の名前 1 万個の font-family を、大きさ 97 通りの tspan 2,000 個が受け継ぐ",
        Either,
        "家の並びを引くのは受け継いだ並びごとに 1 度（引く口は、呼ぶたびに並びの長さだけ払う：約 24 万。tspan ごとに呼べば約 4.8 億で断る。正しければ約 1,500 万で描けるので、断ったら呼ぶ回数を見る）",
        document(200, 100, &format!("{}{LATIN}", family_list(size.of(10_000, 100))), "", &{
            let n = size.of(2000, 20);
            format!(
                "<text y=\"50\">{}</text>",
                each(n, |i| format!("<tspan font-size=\"{}\">ab</tspan>\n", 10 + i % 97))
            )
        }),
    );
    put(
        "text-families-texts-300",
        "200×100・家の名前 1 万個の font-family を、1 字の text 300 個が受け継ぐ",
        Draw,
        "家の並びを解くのは、text ごとでなく文書で 1 度（text ごとに解き直せば、1 回の約 267 万が 300 回で断る。引く口を text ごとに 1 度呼ぶだけなら約 7,200 万）。選び手は 1 つのまま、値の読み直しだけを text ごとにすれば約 2.6 億で、描けることがある：描けても、数えた手間を見る（正しければ、試験の書体では組版まで全部で約 450 万）",
        document(200, 100, &format!("{}{LATIN}", family_list(size.of(10_000, 100))), "", &one_letter(size.of(300, 20))),
    );
    // 36 進の 4 字（どれも違う札）
    let tag = |k: usize| -> String {
        let digit = |d: u32| char::from(b"abcdefghijklmnopqrstuvwxyz0123456789"[k / 36usize.pow(d) % 36]);
        [3, 2, 1, 0].map(digit).iter().collect()
    };
    // 機能の札だけで断ることがあるので、軸の札とは別の文書にする。軸の札は、可変の書体でなければ見ない
    for (name, params, expect, look, family, property, n, spans) in [
        (
            "text-settings-inherited",
            "200×100・機能の札 10 万個の font-feature-settings を、大きさ 97 通りの tspan 1,000 個が受け継ぐ",
            Either,
            "長い指定の確保と、当てはめの計画を立てる回数（1 つが約 1,240 万。区切りごとに立てれば断る。1 度なら指定の読みと合わせて上限の約 1 割で描けるので、断ったら覚えの鍵を見る）",
            LATIN,
            "font-feature-settings",
            size.of(100_000, 100),
            size.of(1000, 20),
        ),
        (
            "text-axes-inherited",
            "200×100・軸の札 1 万個の font-variation-settings を、可変の書体（Roboto Flex・SF）の、大きさ 97 通りの tspan 2,000 個が受け継ぐ",
            Either,
            "座標を求めるのは書体と指定と大きさの組ごとに 1 度（1 回が Roboto Flex で約 59 万・SF で約 16〜23 万。97 通りで約 5,700 万・2,200 万、区切りごとなら約 11.8 億・4.6 億で断る。正しければ描けるので、断ったら覚えの鍵を見る）",
            "'Roboto Flex',system-ui",
            "font-variation-settings",
            size.of(10_000, 100),
            size.of(2000, 20),
        ),
    ] {
        let list = each(n, |k| format!("{}'{}' 1", if k == 0 { "" } else { "," }, tag(k)));
        let tspans = each(spans, |i| format!("<tspan font-size=\"{}\">ab</tspan>\n", 10 + i % 97));
        let body = format!("<text y=\"50\" style=\"{property}:{list}\">{tspans}</text>");
        put(name, params, expect, look, document(200, 100, family, "", &body));
    }
    for (name, params, look, family, property, texts) in [
        (
            "text-settings-texts-1000",
            "200×100・機能の札 1 万個の font-feature-settings を、1 字の text 1,000 個が受け継ぐ",
            "当てはめの計画を立てるのは、text ごとでなく文書で 1 度（1 つが約 105 万。text ごとに立てれば断る）",
            LATIN,
            "font-feature-settings",
            size.of(1000, 20),
        ),
        (
            "text-axes-texts-2000",
            "200×100・軸の札 1 万個の font-variation-settings を、可変の書体（Roboto Flex・SF）の、1 字の text 2,000 個が受け継ぐ",
            "座標を求めるのは、text ごとでなく文書で 1 度（1 回が Roboto Flex で約 59 万・SF で約 16〜23 万。text ごとに求めれば断る）",
            "'Roboto Flex',system-ui",
            "font-variation-settings",
            size.of(2000, 20),
        ),
    ] {
        let list = each(size.of(10_000, 100), |k| format!("{}'{}' 1", if k == 0 { "" } else { "," }, tag(k)));
        let body = format!("<g style=\"{property}:{list}\">\n{}</g>", one_letter(texts));
        put(name, params, Draw, look, document(200, 100, family, "", &body));
    }
    for (name, params, expect, look, n) in [
        (
            "text-missing-100000",
            "1000×1000・別々の、試験の書体のほぼどれにもない字 10 万字を、符号位置の大きい順に（CJK の拡張の漢字 69,489（M PLUS 1p に 7 字だけある）と、私用の面の字）",
            Either,
            "代わりを探す手間が、別々のまとまりの数だけで済む（同じ字を探し直さないことは、text-repeated-missing-10000 で見る。選びだけで、tests/fonts/resvg の 18 書体なら上限の約 75%。システムの書体では必ず断る）",
            size.of(100_000, 200),
        ),
        (
            "text-missing-45000",
            "1000×1000・同じ字の、小さい方から 4 万 5 千字（並びは大きい順）",
            Draw,
            "見つからない字は集めてから並べる（大きい順に来るので、来た順に差し込むと、ずらす手間だけで、1 行 4 バイトでも約 2.5 億。選びと合わせて断る）。見込みは試験の書体のとき（選びは、tests/fonts/resvg の 18 書体なら上限の約 39%。システムの書体では、選びだけで断る）",
            size.of(45_000, 150),
        ),
        (
            "text-missing-3000",
            "1000×1000・同じ字の、小さい方から 3,000 字（並びは大きい順）",
            Draw,
            "見つからない字の報告（システムの書体でも、選びは上限の約 46% で、描く。そこでは 1 割あまりの字が見つかる）",
            size.of(3000, 100),
        ),
    ] {
        let missing = ('\u{20000}'..='\u{2a6df}')
            .chain('\u{2a700}'..='\u{2ebe0}')
            .chain('\u{30000}'..='\u{323af}')
            .chain('\u{f0000}'..='\u{ffffd}');
        let mut missing: Vec<char> = missing.take(n).collect();
        // 小さい順だと、来た順に差し込む作りでも、いつも末尾に足すだけで済んでしまう
        missing.reverse();
        let lines = missing.chunks(500).zip(1..);
        let lines = lines.map(|(l, i)| format!("<text y=\"{}\">{}</text>\n", i * 5, l.iter().collect::<String>()));
        put(name, params, expect, look, document(1000, 1000, LATIN, "", &lines.collect::<String>()));
    }
    put(
        "text-repeated-missing-10000",
        "1000×1000・ほぼどの書体にもない同じ字（U+2A6DF）が 1 字ずつの text × 1 万",
        Draw,
        "同じ字を、text ごとに探し直さない。試験の書体では、数えた手間で見る（選びの全部で約 750〜830 万。探し直せば約 4,200〜6,100 万）。システムの書体なら、探し直せば断る（上限の約 175〜185%）",
        document(1000, 1000, LATIN, "font-size=\"5\"", &{
            each(size.of(10_000, 100), |i| {
                format!("<text x=\"{}\" y=\"{}\">\u{2a6df}</text>\n", i % 100 * 10, 8 + i / 100 * 9)
            })
        }),
    );
    let depth = size.of(1000, 30);
    let nested = |opens: &str| {
        let text = "Nested text ".repeat(size.of(1000, 10));
        document(400, 200, LATIN, "", &format!("<text y=\"100\">{}{text}{}</text>", opens, "</tspan>".repeat(depth)))
    };
    put(
        "text-nested-rotate-1000",
        "400×200・rotate=\"5\" の tspan の入れ子 1,000 段の中の 12,000 字",
        Draw,
        "回す角度を引く手間が 段の数 × 字の数（約 1,200 万）にならない。数えた手間で見る（2 乗でも上限の内で、描ける。12,000 字の組版だけなら約 1,400 万）。どの段も外側の角度を上書きする",
        nested(&"<tspan rotate=\"5\">".repeat(depth)),
    );
    put(
        "text-nested-rotate-outer-1000",
        "400×200・いちばん外だけに rotate=\"5\" のある tspan の入れ子 1,000 段の中の 12,000 字",
        Draw,
        "回す角度を、字ごとに内側から外へ探さない（約 1,200 万）。数えた手間で見る（組版だけなら約 1,400 万）",
        nested(&format!("<tspan rotate=\"5\">{}", "<tspan>".repeat(depth - 1))),
    );
    put(
        "text-nested-length-1000",
        "400×200・textLength=\"5000\" と 1 字のある tspan の入れ子 1,000 段の中の 12,000 字",
        Draw,
        "字の間を合わせる手間が 段の数 × 字の数（約 1,200 万）にならない。数えた手間で見る（組版だけなら約 1,500 万。字は段ごとにあり、どの段も内側の全部をずらす。\
         ADR-227 (2)）",
        // 段に字がないと、項目は内側の 1 つだけで、ずらすものがない
        nested(&"<tspan textLength=\"5000\">a".repeat(depth)),
    );
    put(
        "text-nested-shift-1000",
        "400×200・dx=\"1\" dy=\".1\" と 1 字のある tspan の入れ子 1,000 段の中の 12,000 字",
        Draw,
        "位置の並びを引く手間が 段の数 × 字の数（約 1,200 万）にならない。数えた手間で見る（組版だけなら約 1,500 万）",
        nested(&"<tspan dx=\"1\" dy=\".1\">a".repeat(depth)),
    );
    put(
        "text-length-glyphs-10000",
        "1000×1000・textLength がどれも違う 5 字の text × 1 万（lengthAdjust=\"spacingAndGlyphs\"。横の倍率が 1 万通り）",
        Either,
        "横だけの倍率の数だけ、覚えの組か字の型が増える。正しければ描けるはず（輪郭を数える手間が上限の約 71% の見積もり）。断ったら、鍵の数を見る（鍵の表に差し込みながら並べる誤りは、text-marker-10000 で見る）",
        document(1000, 1000, LATIN, "font-size=\"8\"", &{
            each(size.of(10_000, 30), |i| {
                format!(
                    "<text x=\"{}\" y=\"{}\" lengthAdjust=\"spacingAndGlyphs\" textLength=\"{}.{:03}\">Glyph</text>\n",
                    i % 40 * 25,
                    8 + i / 40 * 4,
                    15 + i / 1000,
                    i % 1000
                )
            })
        }),
    );
    // 空白だけで上限を超えて断ることがあるので、空の tspan とは別の文書にする（1 つにすると、後ろの text まで届かない）
    for (name, params, expect, look, n) in [
        (
            "text-spaces-1000000",
            "200×100・xml:space=\"preserve\" の空白 100 万字と A",
            Either,
            "描くもののない字の手間（空白にも字形の幅がある）。書体の選びと正規化までで上限を超える（区切りと選びだけなら約 5 割）",
            size.of(1_000_000, 300),
        ),
        (
            "text-spaces-100000",
            "200×100・xml:space=\"preserve\" の空白 10 万字と A",
            Draw,
            "描くもののない字の、組版より後ろの手間（区切り・選び・組版は上限の約 4 割）。2 乗なら断る。断らない重さは数えた手間で見る",
            size.of(100_000, 200),
        ),
    ] {
        let body = format!("<text xml:space=\"preserve\" y=\"50\">{}A</text>", " ".repeat(n));
        put(name, params, expect, look, document(200, 100, LATIN, "", &body));
    }
    put(
        "text-empty-tspans-100000",
        "200×100・A と B の間に、中身のない tspan 10 万個",
        Draw,
        "空の tspan は、組版の区切りも塗りの区切りも持たない（10 万個にならない）。数えた手間で見る（組版の区切り 1 つは、当てはめの計画を覚えていれば約 1,900 なので、10 万個に組んでも約 1.9 億で描ける。計画を毎回立てれば断る）。それでも A と B は、塗りでは別の区切り（組版では 1 つ。ADR-227 (4)）",
        document(200, 100, LATIN, "", &{
            let empty = "<tspan/>".repeat(size.of(100_000, 50));
            format!("<text y=\"80\">A{empty}B</text>")
        }),
    );
    // 図の中に置く（基線が 0 のままだと、字はほぼ全部が図の上に出て、描く段が飛ばす）
    let extreme = |names: &[&str], numbers: &[&str]| {
        let all = names.iter().flat_map(|a| numbers.iter().map(move |v| (a, v)));
        let body = all.map(|(a, v)| {
            let place = if *a == "y" { "" } else { " y=\"100\"" };
            format!("<text{place} {a}=\"{v}\">A bc<tspan {a}=\"{v}\">d</tspan>e</text>\n")
        });
        document(400, 200, LATIN, "font-size=\"20\"", &body.collect::<String>())
    };
    let stroke = "stroke=\"red\" stroke-width";
    let names = [
        "x",
        "y",
        "dx",
        "dy",
        "rotate",
        "letter-spacing",
        "word-spacing",
        "font-size",
        "textLength",
        "lengthAdjust=\"spacingAndGlyphs\" textLength",
    ];
    put(
        "text-extreme-numbers",
        "400×200・位置・ずれ・角度・字の間・語の間・大きさ・長さを ±1e38・3.4e38・1e-38・0・-1 に、線の太さを -1e38・1e-38・0・-1 にした text 1 つずつ（y のほかは y=\"100\"）。長さは 60 も",
        Draw,
        "あふれと 0 での割り算（NaN・∞ を値に入れない。負の大きさと長さは無いものとする）。誤っても字が消えるだけで、描くか断るかにも手間にも出ないので、text を 1 つずつの文書にして絵で見る（例：textLength=\"60\" は、字が 1 つの tspan の字の間を 0 で割る誤りなら、後ろの e が消える）。どれも図形の道なら描けるので、1 つでも文書を断らせたら、残りの値は計画の段（ずらしの整数・字の型の箱）に届かない",
        {
            let rest = extreme(&[stroke], &["-1e38", "1e-38", "0", "-1"]);
            let lengths = extreme(&names[8..], &["60"]);
            let after = |all: &str| all.split_once('\n').map_or(String::new(), |r| r.1.to_string());
            extreme(&names, &["1e38", "-1e38", "3.4e38", "1e-38", "0", "-1"])
                .replace("\n</svg>\n", &after(&lengths))
                .replace("\n</svg>\n", &after(&rest))
        },
    );
    // 図形の道では、計画の手間が張り付いて文書ごと断るので、ほかの極端な数とは別の文書にする
    put(
        "text-extreme-strokes",
        "400×200・線の太さを 1e38・3.4e38 にした text 1 つずつ",
        Either,
        "線の広がりの箱と手間のあふれ（図形の道なら、計画の手間が上限に張り付いて断る。描けたら、箱があふれて線を描いていない誤りを疑う）",
        extreme(&[stroke], &["1e38", "3.4e38"]),
    );
    // f64 の途中の値があふれるのは 1e155 あたりから
    put(
        "text-extreme-doubles",
        "400×200・位置・ずれ・角度・字の間・語の間・大きさ・長さを 1e300・1.7e308 にした text 1 つずつ",
        Either,
        "f64 でも途中の値があふれる大きさ（text-extreme-numbers の数では、f64 はあふれない）。断らなければ、text-extreme-numbers と同じく絵で見る",
        extreme(&names, &["1e300", "1.7e308"]),
    );
    put(
        "text-x-list-1000000",
        "200×100・x の並び 100 万個・字は 1 つ",
        Draw,
        "位置の並びの確保（字の数より長い並び）。数えた確保の山で見る（描くか断るかには出ない。全部を持てば約 8 MB）",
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
        "線形の変形の数だけ字の型が増える。正しければ断るはず（輪郭を数える手間だけで上限の約 1.6 倍の見積もり）。描けたら、数え漏れか、鍵の切り方を見る",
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
        "向きの数だけ字の型が増える・頂点ごとの字の数。正しければ描けるはず（輪郭を数える手間が上限の約 68% と、頂点の分の見積もり）。断ったら、鍵の表に差し込みながら並べていないかを見る（向きは頂点の順にばらばらなので、必ず断る）",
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
        "覚えの組の数（計算した値が違う影の木ごとに組み直す。1/100 px に切った大きさを鍵にするなら 1,000 組）。正しければ断るはず（組版だけで上限の約 4.9 倍の見積もり）。描けたら、数え漏れか、鍵の切り方を見る",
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
        "倍率の数だけ、覚えの組も字の型も増える（覚えの鍵に text までの倍率が入る。計画 §3.4。1/100 px に切った大きさを鍵にするなら 1,000 組）。覚えの組だけで断ることがあるので、字の型の側は text-rotate-list-100000 で見る。正しければ断るはず（text-use-contexts-10000 と同じ量。組版の覚えを倍率と分ける作りでも、字の型の輪郭だけで上限の約 1.8 倍の見積もり）。描けたら、数え漏れか、鍵の切り方を見る",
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
        "tref は描かない。たどりが参照先に降りない。数えた手間で見る（正しければ、組版はほぼ 0。参照先を 1 度だけ組む誤りは、上限の約 45% で描ける。参照ごとなら 10 億字で断る）",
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
        "feImage の参照先の文字の見積もりの漏れ（漏れていれば、見積もりの段を通ったあと、木を作る段・計画・描く段のどれかの手間か確保が、見積もりを超えて断る。参照の倍だけの漏れは断らないことがあるので、数えた木の手間の見積もりに、参照の数の 100 が掛かっているかを見る）",
        document(400, 200, LATIN, "", &{
            let rects = "<rect width=\"400\" height=\"200\" filter=\"url(#f)\"/>\n".repeat(size.of(100, 3));
            format!(
                "<defs><g id=\"t\">{lines}</g><filter id=\"f\"><feImage xlink:href=\"#t\"/></filter></defs>\n{rects}"
            )
        }),
    );
    put(
        "text-filtered-tile",
        "400×200・約 1,000 字の text × 10 の 400×200 のタイルの pattern で塗った全面の rect 100 個に、ぼかしの filter を掛ける（木を作る手間は約 100 万字の分で、塗るタイルは 1 枚を共有する）",
        Draw,
        "filter の中の pattern のタイルの文字の見積もりの漏れ（漏れていれば、見積もりの段を通ったあと、木を作る段か計画の段の手間が見積もりを超えて断る。参照の倍だけの漏れは断らないので、数えた木の手間の見積もりに、参照の数の 100 が掛かっているかを見る。描く段は、ほぼ全部がぼかしの手間）",
        document(400, 200, LATIN, "", &{
            let rects =
                "<rect width=\"400\" height=\"200\" fill=\"url(#p)\" filter=\"url(#f)\"/>\n".repeat(size.of(100, 3));
            format!(
                "<defs><pattern id=\"p\" patternUnits=\"userSpaceOnUse\" width=\"400\" height=\"200\">{lines}</pattern><filter id=\"f\"><feGaussianBlur stdDeviation=\"1\"/></filter></defs>\n{rects}"
            )
        }),
    );
    for (name, params, look, attrs, (words, rows)) in [
        (
            "text-hair-strokes",
            "1000×1000・大きさ 8 の 240 字 × 200 行に、太さ 0.01 の線（全部の字が図の中にある）",
            "字ごとに描く道（線）の見積もり。正しければ描けるはず（1 字ずつの path に替えて、輪郭を数える手間が上限の約 8 割・計画が約 1 割）。断ったら、字の数より多く数えていないかを見る",
            "stroke-width=\".01\"",
            size.of((16, 200), (2, 2)),
        ),
        (
            "text-fine-dashes",
            "1000×1000・大きさ 8 の 6,000 字 × 20 に、太さ 0.5・破線 0.01 の線（図の中は約 5,000 字）",
            "字ごとに描く道（線と破線）の見積もり。正しくても計画の手間が上限とほぼ同じ（1 字ずつの path に替えて 0.99〜1.05 倍）なので、描いても断ってもよい。描いたら数えた計画の手間（約 42 億）を、断ったら見積もりの段であることを見る",
            "stroke-width=\".5\" stroke-dasharray=\".01\"",
            size.of((400, 20), (2, 2)),
        ),
    ] {
        let line = "Dashed outline ".repeat(words);
        let body = each(rows, |i| format!("<text y=\"{}\">{line}</text>\n", 10 + i * (980 / rows)));
        let attrs = format!("font-size=\"8\" fill=\"none\" stroke=\"#000\" {attrs}");
        put(name, params, Either, look, document(1000, 1000, LATIN, &attrs, &body));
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

#[cfg(test)]
mod tests {
    use super::*;

    /// ` 属性="…"` の値。
    fn values<'a>(svg: &'a str, key: &str) -> Vec<&'a str> {
        let key = format!(" {key}=\"");
        svg.split(key.as_str()).skip(1).filter_map(|s| s.split_once('"')).map(|s| s.0).collect()
    }

    fn distinct<T: Ord>(mut v: Vec<T>) -> usize {
        v.sort_unstable();
        v.dedup();
        v.len()
    }

    /// 説明に書いた数だけ、違うもの・くり返すものがある（作り方を変えたときに、狙いの数が黙って減らない）。
    #[test]
    fn inputs_have_the_numbers_they_say() {
        let all = bombs(Size::Full);
        let input = |name: &str| all.iter().find(|i| i.name == name).unwrap_or_else(|| panic!("{name} がない"));
        // 違う値の数
        for (name, key, n) in [
            ("text-use-doubling-size", "font-size", 12),
            ("text-optical-sizes-10000", "font-size", 10_000),
            ("text-use-contexts-10000", "font-size", 10_000),
            ("text-use-scales-10000", "transform", 10_000),
            ("text-length-glyphs-10000", "textLength", 10_000),
            ("font-gsub-doubling-short", "font-size", 10_000),
            ("font-gsub-plans-10000", "style", 10_000),
            ("font-var-regions", "style", 1000),
            ("font-same-family-4096", "font-weight", 999),
        ] {
            // 根の大きさなど、1 つだけの値も数に入る
            let got = distinct(values(&input(name).svg, key));
            assert!((n..=n + 1).contains(&got), "{name} の {key}：{got}");
        }
        let angles = values(&input("text-rotate-list-100000").svg, "rotate");
        assert_eq!(distinct(angles.iter().flat_map(|a| a.split(' ')).collect()), 100_000);
        let letters = |name: &str| input(name).svg.chars().filter(|c| !c.is_ascii()).collect::<Vec<char>>();
        for (name, n) in [("text-missing-100000", 100_000), ("text-missing-45000", 45_000), ("text-missing-3000", 3000)]
        {
            let letters = letters(name);
            assert!(letters.len() == n && letters.is_sorted_by(|a, b| a > b), "{name}：大きい順の、別々の字");
        }
        assert_eq!(distinct(letters("text-usual-japanese")), 571);
        let english = &input("text-usual-english").svg;
        let words = english.split('<').filter_map(|p| p.split_once('>')).flat_map(|p| p.1.split_whitespace());
        assert_eq!(distinct(words.collect()), 727, "別々の語");
        // 段の大きさの積がどれも違う・終わりの行まで図の中にある
        for (name, last) in [
            ("text-use-doubling-size", "\"102.048%\""),
            ("text-hair-strokes", "<text y=\"806\">"),
            ("text-length-glyphs-10000", " y=\"1004\""),
            ("text-families-texts-300", "<text x=\"95\" y=\"17\">"),
            ("text-settings-texts-1000", "<text x=\"195\" y=\"34\">"),
            ("text-axes-texts-2000", "<text x=\"195\" y=\"59\">"),
            ("text-repeated-missing-10000", "<text x=\"990\" y=\"899\">"),
            ("text-use-contexts-10000", " y=\"999\" font-size=\"19.999\""),
            ("text-optical-sizes-10000", " font-size=\"107.990\""),
        ] {
            assert!(input(name).svg.contains(last), "{name} に {last} がない");
        }
        for (name, n) in [
            ("text-settings-inherited", 100_000),
            ("text-axes-inherited", 10_000),
            ("text-settings-texts-1000", 10_000),
            ("text-axes-texts-2000", 10_000),
        ] {
            let lists = values(&input(name).svg, "style");
            let list = lists.iter().max_by_key(|l| l.len()).expect("指定");
            let tags = list.split('\'').skip(1).step_by(2).collect();
            assert_eq!(distinct(tags), n, "{name} の別々の札");
        }
        // くり返しの数
        for (name, what, n) in [
            ("text-use-400", "<use ", 400),
            ("text-use-wide-400", "<use ", 400),
            ("text-title-on-a-figure", "<rect ", 1000),
            ("text-title-on-a-figure", "<use ", 1000),
            ("text-marks-missing-100000", "\u{301}", 99_999),
            ("text-marks-missing-100000", "\u{301}\u{1dfa}</text>", 1),
            ("text-repeated-missing-10000", ">\u{2a6df}</text>", 10_000),
            ("text-families-texts-300", "<text ", 300),
            ("text-settings-texts-1000", "<text ", 1000),
            ("text-axes-texts-2000", "<text ", 2000),
            ("text-tspans-1000", "<tspan>A", 1000),
            ("text-redraw-pattern-3000", " fill=\"url(#p)\"", 3000),
            ("text-redraw-clip-3000", " clip-path=\"url(#p)\"", 3000),
            ("text-redraw-mask-3000", " mask=\"url(#p)\"", 3000),
            ("text-marks-100000", "\u{301}", 100_000),
            ("text-marks-sorted-100000", "\u{345}\u{301}\u{323}\u{327}\u{334}", 20_000),
            ("text-families-100000", ",F", 99_999),
            ("text-settings-inherited", "' 1", 100_000),
            ("text-axes-inherited", "' 1", 10_000),
            ("text-nested-rotate-1000", " rotate=\"5\"", 1000),
            ("text-nested-rotate-outer-1000", " rotate=\"5\"", 1),
            ("text-nested-rotate-outer-1000", "<tspan>", 999),
            ("text-nested-length-1000", " textLength=\"5000\">a<", 999),
            ("text-extreme-numbers", "<text", 66),
            ("text-extreme-strokes", "<text", 2),
            ("text-extreme-doubles", "<text", 20),
            ("text-nested-shift-1000", " dx=\"1\" dy=\".1\">a<", 999),
            ("text-x-list-1000000", "9 ", 999_999),
            ("text-marker-10000", "L", 10_001),
            ("text-tref-10000", "<tref ", 10_000),
            ("text-empty-tspans-100000", "<tspan/>", 100_000),
            ("font-huge-glyphs", "font-size=\"1000\"", 1),
            ("font-huge-glyphs-256", "font-size=\"256\"", 1),
            ("font-huge-glyphs-20", "font-size=\"20\"", 1),
        ] {
            assert_eq!(input(name).svg.matches(what).count(), n, "{name} の {what}");
        }
        // TTC の頭の書体の数
        let faces = |name: &str| -> u32 {
            input(name).fonts.iter().map(|f| u32::from_be_bytes([f[8], f[9], f[10], f[11]])).sum()
        };
        assert_eq!([faces("font-same-family-4096"), faces("font-faces-4097")], [4096, 4097]);
        let names: Vec<&str> = all.iter().map(|i| i.name).collect();
        assert_eq!(distinct(names.clone()), names.len(), "名前が重なる");
    }

    /// 狙いを決める属性と値（名前の頭が合う入力の、大きい版と小さい版の両方にある）。個数と形が同じでも、値だけで弱くなる。
    const KEEP: [(&str, &[&str]); 52] = [
        ("text-chunk-", &[" width=\"64\" height=\"64\"", " font-size=\"1\">", "<text y=\"1\">AAAAA"]),
        ("text-labels-", &[" width=\"64\" height=\"64\"", " font-size=\"1\">", "<text y=\"1\">ABABA"]),
        ("text-usual-labels-", &[" width=\"64\" height=\"64\"", " font-size=\"1\">", "<text y=\"1\">ABABA"]),
        ("text-usual-rows-", &[" width=\"64\" height=\"64\"", " font-size=\"1\">", "<tspan x=\"0\" y=\"9\">ABABA"]),
        ("text-use-400", &[" width=\"64\" height=\"64\"", " font-size=\"1\">", "<text id=\"t\" y=\"1\">AAAAA"]),
        ("text-use-wide-400", &[" width=\"700\" height=\"64\"", " font-size=\"1\">", "<text id=\"t\" y=\"1\">AAAAA"]),
        ("text-tspans-", &[" width=\"64\" height=\"64\"", " font-size=\"1\">", "<text y=\"1\"><tspan>A"]),
        (
            "text-redraw-",
            &[
                " width=\"64\" height=\"64\"",
                " font-size=\"1\">",
                "<text y=\"8\" fill=\"#fff\">AAAAA",
                "<rect width=\"10\" height=\"10\" ",
            ],
        ),
        ("text-missing-", &["<text y=\"5\">", " width=\"1000\" height=\"1000\""]),
        ("text-nested-", &["Nested text"]),
        ("text-repeated-missing-", &[" font-size=\"5\">", "<text x=\"0\" y=\"8\">\u{2a6df}</text>"]),
        ("text-families-texts-", &["\"F0,F1,F2,", "'Noto Sans',Helvetica\"", "<text x=\"5\" y=\"10\">a</text>"]),
        (
            "text-settings-texts-",
            &["<g style=\"font-feature-settings:'aaaa' 1,'aaab' 1", "<text x=\"5\" y=\"10\">a</text>"],
        ),
        (
            "text-axes-texts-",
            &[
                "font-family=\"'Roboto Flex',system-ui\"",
                "<g style=\"font-variation-settings:'aaaa' 1,'aaab' 1",
                "<text x=\"5\" y=\"10\">a</text>",
            ],
        ),
        (
            "text-title-",
            &[" width=\"1000\" height=\"700\"", "<text x=\"40\" y=\"200\" font-size=\"96\" fill=\"#fff\">Title"],
        ),
        ("text-use-doubling-", &["<text id=\"u0\" y=\"20\">Bombs", " font-size=\"10\"", " x=\"6\" y=\"0\""]),
        ("text-use-doubling-size", &["\"100.001%\"", "\"100.002%\"", "\"100.004%\"", "\"100.008%\""]),
        ("text-use-contexts-", &["<text id=\"t\">Shadow", " y=\"29\" font-size=\"10.029\""]),
        (
            "text-use-scales-",
            &["<text id=\"t\" font-size=\"10\">Shadow", " transform=\"translate(0 29) scale(1.0029)\""],
        ),
        ("text-marks-", &["<text x=\"100\" y=\"150\" font-size=\"60\">a"]),
        ("text-rotate-list-", &["<text y=\"3\" rotate=\"0.720 0.723 "]),
        (
            "text-usual-english",
            &[" y=\"20\" font-size=\"12\"", " y=\"35\" font-size=\"20\" stroke=\"#c00\" stroke-width=\".4\""],
        ),
        (
            "text-usual-japanese",
            &[" y=\"20\" font-size=\"12\"", " y=\"35\" font-size=\"20\" stroke=\"#c00\" stroke-width=\".4\""],
        ),
        ("text-use-doubling-style", &["\"bold\"", "\"italic\"", "\"condensed\"", "letter-spacing=\"1\""]),
        ("text-optical-sizes-", &["font-family=\"'Roboto Flex',system-ui\"", " font-size=\"8.000\"", "\">Rg</tspan>"]),
        ("text-settings-inherited", &["style=\"font-feature-settings:'aaaa' 1,'aaab' 1"]),
        ("text-axes-inherited", &["font-family=\"'Roboto Flex',system-ui\"", ":'aaaa' 1,'aaab' 1"]),
        ("text-nested-rotate-1000", &["<tspan rotate=\"5\"><tspan rotate=\"5\">"]),
        ("text-nested-rotate-outer-1000", &["<text y=\"100\"><tspan rotate=\"5\"><tspan><tspan>"]),
        ("text-length-glyphs-", &[" lengthAdjust=\"spacingAndGlyphs\" textLength=\"15.", "\">Glyph</text>"]),
        ("text-spaces-", &["<text xml:space=\"preserve\" y=\"50\">          "]),
        ("text-empty-tspans-", &["<text y=\"80\">A<tspan/><tspan/>", "<tspan/>B</text>"]),
        (
            "text-extreme-numbers",
            &[
                " y=\"100\" x=\"1e38\"",
                "<text y=\"-1e38\"",
                " y=\"100\" dy=\"3.4e38\"",
                " y=\"100\" rotate=\"1e38\"",
                " y=\"100\" letter-spacing=\"3.4e38\"",
                " y=\"100\" font-size=\"3.4e38\"",
                " y=\"100\" font-size=\"1e-38\"",
                " y=\"100\" textLength=\"0\"",
                " y=\"100\" textLength=\"60\">A bc<tspan textLength=\"60\">d</tspan>e<",
                " lengthAdjust=\"spacingAndGlyphs\" textLength=\"3.4e38\"",
                " stroke=\"red\" stroke-width=\"-1e38\"",
            ],
        ),
        ("text-extreme-doubles", &[" y=\"100\" font-size=\"1.7e308\"", "</tspan>e</text>", " y=\"100\" x=\"1e300\""]),
        ("text-extreme-strokes", &[" y=\"100\" stroke=\"red\" stroke-width=\"1e38\"", "stroke-width=\"3.4e38\""]),
        (
            "text-marker-",
            &[
                "<marker id=\"m\" orient=\"auto\" markerWidth=\"40\" markerHeight=\"10\"",
                " marker-mid=\"url(#m)\"",
                "<text y=\"8\" font-size=\"10\">L",
            ],
        ),
        ("text-tref-", &["<text y=\"50\"><tref xlink:href=\"#t\"/></text>", "<text id=\"t\">tref "]),
        (
            "text-fe-image",
            &[
                "<g id=\"t\"><text y=\"20\">F",
                "<text y=\"182\">F",
                "<feImage xlink:href=\"#t\"/>",
                "<rect width=\"400\" height=\"200\" filter=\"url(#f)\"",
            ],
        ),
        (
            "text-filtered-tile",
            &[
                " height=\"200\"><text y=\"20\">F",
                "<text y=\"182\">F",
                "<rect width=\"400\" height=\"200\" fill=\"url(#p)\" filter=\"url(#f)\"",
                "<feGaussianBlur stdDeviation=\"1\"/>",
            ],
        ),
        (
            "text-hair-strokes",
            &[" font-size=\"8\" fill=\"none\" stroke=\"#000\" stroke-width=\".01\"", "<text y=\"10\">D"],
        ),
        ("text-fine-dashes", &[" stroke=\"#000\" stroke-width=\".5\" stroke-dasharray=\".01\"", "<text y=\"10\">D"]),
        ("text-bench-english", &[" font-size=\"16\""]),
        ("text-bench-japanese", &[" font-size=\"16\""]),
        ("text-bench-mixed", &[" font-size=\"16\""]),
        ("text-bench-large", &[" font-size=\"320\""]),
        ("text-bench-small", &[" font-size=\"6\""]),
        ("text-bench-variable", &["'Roboto Flex'", " font-weight=\"100\"", " font-weight=\"300\"", ":ultra-condensed"]),
        ("text-bench-aat", &["'Sumie Test AAT'", " font-size=\"16\""]),
        (
            "font-same-family-repeated",
            &["<tspan font-weight=\"1\" x=\"0\" y=\"10\">漢</tspan>", "<tspan font-weight=\"901\" x=\"36\" "],
        ),
        ("font-gvar-", &[" font-weight=\"900\"", "<text x=\"4\" y=\"24\">A"]),
        ("font-var-regions", &["font-variation-settings:'wght'"]),
        ("font-huge-glyphs", &[" fill-opacity=\".01\""]),
    ];

    #[test]
    fn inputs_keep_the_values_that_matter() {
        for size in [Size::Full, Size::Small] {
            let all = [bombs(size), benches(size)].concat();
            for (name, wants) in KEEP {
                let mut found = all.iter().filter(|i| i.name.starts_with(name)).peekable();
                assert!(found.peek().is_some(), "{name} がない");
                for (i, want) in found.flat_map(|i| wants.iter().map(move |w| (i, w))) {
                    assert!(i.svg.contains(want), "{size:?} の {} に {want} がない", i.name);
                }
            }
            // 指す先のない参照は、狙いの中身を使わない
            for i in &all {
                for id in ["url(#", "href=\"#"].iter().flat_map(|r| i.svg.split(r).skip(1)) {
                    let id = id.split([')', '"']).next().unwrap_or_default();
                    assert!(i.svg.contains(&format!(" id=\"{id}\"")), "{size:?} の {}：#{id} がない", i.name);
                }
            }
        }
        // 小さい版は、初めの 4 段だけ
        let all = bombs(Size::Full);
        let styles = &all.iter().find(|i| i.name == "text-use-doubling-style").expect("爆弾").svg;
        for want in ["\"2\"", "\"small-caps\"", ":none\"", ":'liga' 0\"", "=\"ja\"", "=\"'Noto Serif',Times\""] {
            assert!(styles.contains(want), "{want}");
        }
    }

    /// 入力 1 つの形：字の数・要素の数・違う要素（名前と属性）の数・いちばん長い属性の値・書体の数とバイト数・根の家の並び（頭の
    /// 40 字）・見込み・使う要素と属性と CSS の性質の名前。
    fn shape(i: &Input) -> String {
        let (mut chars, mut tags, mut longest) = (0, Vec::new(), 0);
        let mut names = std::collections::BTreeSet::new();
        for piece in i.svg.split('<').skip(1) {
            let (tag, text) = piece.split_once('>').expect("要素の終わり");
            chars += text.chars().filter(|&c| c != '\n').count();
            if tag.starts_with('/') {
                continue;
            }
            tags.push(tag);
            names.insert(tag.split([' ', '/']).next().unwrap_or_default().to_string());
            // 属性の値に `"` はない
            for pair in tag.split('"').collect::<Vec<_>>().as_chunks::<2>().0 {
                let (name, value) = (pair[0].trim().trim_end_matches('='), pair[1]);
                let name = name.rsplit(' ').next().unwrap_or_default();
                longest = longest.max(value.len());
                names.insert(format!("@{name}"));
                if name == "style" {
                    let properties = value.split(';').filter_map(|p| p.split_once(':'));
                    names.extend(properties.map(|p| format!(":{}", p.0.trim())));
                }
            }
        }
        let (count, bytes) = (i.fonts.len(), i.fonts.iter().map(Vec::len).sum::<usize>());
        let names = names.into_iter().collect::<Vec<_>>().join(" ");
        let family: String = values(&i.svg, "font-family")[0].chars().take(40).collect();
        let all = tags.len();
        format!(
            "字 {chars}・要素 {all}・違う要素 {}・長い値 {longest}・書体 {count}（{bytes}）・家 {family}・見込み {}：{names}",
            distinct(tags),
            i.expect.text()
        )
    }

    /// 大きい版も小さい版も、`shapes.txt` に書いた形のまま。作り方を変えたら、出た行に直す：字・要素・書体の量が減ったり、狙いの
    /// 属性が消えたりしたら、爆弾が弱くなっていないかを見る。
    #[test]
    fn inputs_have_the_recorded_shapes() {
        let mut lines = Vec::new();
        for (size, mark) in [(Size::Full, "大"), (Size::Small, "小")] {
            for i in bombs(size).iter().chain(&benches(size)) {
                lines.push(format!("{} {mark} {}", i.name, shape(i)));
                // 書体の爆弾は、どれも自分の書体を名指しする
                assert!(i.fonts.is_empty() || i.svg.contains("font-family=\"'Sumie Bomb'\""), "{}", i.name);
            }
        }
        lines.sort_unstable();
        let recorded: Vec<&str> = include_str!("text_bombs/shapes.txt").lines().collect();
        let changed: Vec<&String> = lines.iter().filter(|l| !recorded.contains(&l.as_str())).collect();
        let gone: Vec<&&str> = recorded.iter().filter(|r| !lines.iter().any(|l| l == *r)).collect();
        assert!(changed.is_empty() && gone.is_empty(), "shapes.txt と違う。\n今：{changed:#?}\n記録：{gone:#?}");
    }
}
