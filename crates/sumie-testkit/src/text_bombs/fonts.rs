//! 書体の爆弾（`font-*`）：敵対的な書体と、それを使う SVG。書体はどれも家の名前が [`FAMILY`]。

use super::{Expect, Input, Size, each};
use crate::font_gen::aat::{self, table_of};
use crate::font_gen::glyph::{Cff, Part, Pt, charstring, composite, simple};
use crate::font_gen::ot::{
    Anchor, Classes, GdefSpec, LayoutSpec, Lookup, Spec, Sub, VariationRow, hostile, lettered as short_font,
};
use crate::font_gen::{
    Be, FontBuilder, Os2, Selector, VarData, cmap, cmap4_bomb, cmap12, cmap14, collection, english, fvar,
    gdef_with_store, hvar, name, named_font, os2, post, sbix, var_store,
};

/// 書体の家の名前。
const FAMILY: &str = "Sumie Bomb";

/// 400 × 400 の四角。
const SQUARE: &[Pt] = &[(0, 0, true), (400, 0, true), (400, 400, true), (0, 400, true)];

/// 名前・太さなどの表を足す（あれば置き換える）。
fn named(f: FontBuilder) -> FontBuilder {
    let names = [english(1, FAMILY), english(2, "Regular"), english(6, "SumieBomb-Regular")];
    f.table(b"name", name(&names))
        .table(b"OS/2", os2(&Os2 { x_height: 500, cap_height: 700, ..Os2::default() }))
        .table(b"post", post(0))
}

/// 0 番のほかの `glyphs` 個の字形を、四角にする。
fn boxes(f: FontBuilder, glyphs: usize) -> FontBuilder {
    let shapes: Vec<Vec<u8>> = (0..glyphs).map(|g| if g == 0 { vec![] } else { simple(&[SQUARE]) }).collect();
    f.with_glyf(&shapes, true)
}

/// 字 A から順に字形 1 から後ろを当てた、`glyphs` の輪郭の書体（送りは 500）。
fn lettered(upem: u16, glyphs: &[Vec<u8>]) -> FontBuilder {
    named(FontBuilder::new(upem, &vec![(upem / 2, 0); glyphs.len()]).with_glyf(glyphs, true))
        .table(b"cmap", latin(glyphs.len()))
}

/// U+0041 から順に、字形 1 から後ろの `cmap`。
fn latin(glyphs: usize) -> Vec<u8> {
    let more = u32::try_from(glyphs - 2).expect("字形は 2 つ以上");
    cmap(&[(3, 10, cmap12(12, &[[0x41, 0x41 + more, 1]]))])
}

/// 筆記体のつなぎ 2 つで結びが輪になり（字形 1・2・3 の並び）、その輪の上に記号（字形 5）を載せる GPOS。
fn ring() -> Spec {
    let point = |x, y| Some(Anchor::new(x, y));
    // 1 → 3（間の基本の字を飛ばす）と、1 → 2 → 3
    let far = Lookup {
        flag: 2,
        ..Lookup::new(3, vec![Sub::Cursive(vec![(1, None, point(500, 40)), (3, point(0, 0), None)])])
    };
    let near = vec![(1, None, point(500, 1000)), (2, point(0, 0), point(500, 20000)), (3, point(0, 0), None)];
    let near = Lookup::new(3, vec![Sub::Cursive(near)]);
    let mark = Sub::Marks(1, vec![(5, 0, Anchor::new(0, 0))], vec![(3, vec![point(0, 1)])]);
    Spec {
        gdef: Some(GdefSpec { classes: Some(Classes::of(&[(2, 1), (5, 3)])), ..GdefSpec::default() }),
        gpos: Some(LayoutSpec::simple(&[(*b"mark", vec![0, 1, 2])], vec![far, near, Lookup::new(4, vec![mark])])),
        ..Spec::default()
    }
}

/// 書体の爆弾の SVG（大きさ 20 の文を、`lines` ごとに 1 行）。
fn page(attrs: &str, lines: &[String]) -> String {
    let body = each(lines.len(), |i| format!("<text x=\"4\" y=\"{}\">{}</text>\n", 24 * (i + 1), lines[i]));
    super::document(400, 200, &format!("'{FAMILY}'"), &format!("font-size=\"20\" {attrs}"), &body)
}

pub(super) fn bombs(size: Size) -> Vec<Input> {
    let mut out = Vec::new();
    layout(size, &mut out);
    outlines(size, &mut out);
    lies(size, &mut out);
    sets(size, &mut out);
    out
}

fn one(name: &'static str, params: &str, expect: Expect, look: &'static str, svg: String, f: Vec<u8>) -> Input {
    Input { name, params: params.into(), expect, look, svg, fonts: vec![f] }
}

/// GSUB・GPOS・`kern`（単位 O の爆弾の全部）と、留まり続ける AAT の表。
fn layout(size: Size, out: &mut Vec<Input>) {
    const NOTES: [(&str, &str, &str, &str); 14] = [
        (
            "doubling",
            "font-gsub-doubling",
            "1 → 2 の置き換えを 600 回重ねる GSUB（2^600 倍）",
            "字形の伸びの頭打ち（字形の数で見る：約 19 万。なければ歩数の頭打ちで止まるまで、約 155 万に増える）",
        ),
        (
            "nested-doubling",
            "font-gsub-nested-doubling",
            "文脈の中から 1 → 2 の置き換えを 70 回呼ぶ GSUB（どれも同じ場所に当てるので、2 の冪にはならず、1 字が 65 字形になる）",
            "入れ子の中の字形の伸びの頭打ち（字形の数で見る：約 19 万。なければ 39 万で、描ける）",
        ),
        (
            "nested-growth",
            "font-gsub-nested-growth",
            "63 段の入れ子の底で 1 字形を 64 に増やす GSUB",
            "場所のずらしが段の数だけ重なる手間を、歩数に数える（数えなければ、歩数でなく字形の数の頭打ちで止まる）",
        ),
        (
            "mutual",
            "font-gsub-mutual",
            "互いを 3 回ずつ呼ぶ文脈の lookup 2 つ",
            "入れ子の歩数の頭打ち。深さの頭打ちは、数えた確保の山で見る（約 0.4 MB。なければ約 193 MB）。入れ子の記録 1 つの 1 歩は、数えた手間で見る（約 6,300 万。数えなければ、副表の歩が代わりに使われて約 7,200 万）",
        ),
        (
            "shared-features",
            "font-gsub-shared-features",
            "同じ 4,000 個の lookup の並びを指す feature 6 つと、可変の条件 1,000 行",
            "区切りの始め（当てはめの計画）の仕事の頭打ち（計画の歩数で見る：2^14。なくても描ける。lookup の並びだけで届く。可変の条件を数えることは font-gsub-variations で見る）",
        ),
        (
            "repeated-feature",
            "font-gsub-repeated-feature",
            "同じ feature を 17,000 回指す言語の系",
            "区切りの始め（当てはめの計画）の仕事の頭打ち（計画の歩数で見る：2^14。なくても描ける）",
        ),
        (
            "cursive-swing",
            "font-gpos-cursive-swing",
            "向きが行き来する筆記体のつなぎの lookup 600 個（結びの根が並びの端から端へ移る）",
            "結びの根を移し替えるときの、長い鎖のたどり・再帰しない（位置を足す仕上げの鎖は font-gpos-cursive-chain、輪と、記号の高さのたどりの歩数は font-gpos-ring）。根の移し替えの歩数を払いごと数え漏らしても、頭打ちに隠れてここでは見えない（font-gpos-cursive-few で見る）",
        ),
        (
            "mark-chain",
            "font-gpos-mark-chain",
            "1 つの基本の字に連なる記号の長い並びと、記号の位置の lookup 600 個",
            "記号の位置の lookup の歩数の頭打ち（さかのぼる手間が 2 乗にならないことは font-gpos-mark-chain-once で見る）",
        ),
        (
            "long-rules",
            "font-gsub-long-rules",
            "終わりの 1 字形だけが合わない 1,000 字形の規則 100 個",
            "照らす字形 1 つに 1 歩を数える（歩数の頭打ちで止まる）",
        ),
        (
            "many-subtables",
            "font-gsub-many-subtables",
            "当たらない副表 1,000 個の lookup × 40（1 歩の手間がいちばん大きい）",
            "副表の数の歩数・時間 ÷ 手間（正しくても、組版は見積もりの段の上限 2^28 の約 73%。断ったら、1 歩の手間の係数を見る）",
        ),
        (
            "far-pairs",
            "font-gpos-far-pairs",
            "間の記号をすべて飛ばして探す組の lookup 600 個",
            "飛ばす字形の歩数。歩数で見る（数えなくても描ける）",
        ),
        (
            "one-cluster",
            "font-gsub-one-cluster",
            "1 字を 16 の字形に増やし、増えた字形どうしで合字を重ねる GSUB（まとまりは 1 字のまま。字をまたぐのは font-gsub-cluster-positions）",
            "増やすのと合字をくり返す歩数・同じまとまりの字形どうしの合字",
        ),
        (
            "wide-kern",
            "font-kern-wide",
            "どの組にも値のある OpenType の kern の副表 600 個",
            "見る副表の数の頭打ち（64 個まで）。歩数と手間で見る（約 38 万歩・上限の約 4%。なければ約 360 万歩・約 35% で、まだ描ける）",
        ),
        (
            "long-joins",
            "font-gsub-long-joins",
            "63 字形の長い合字が、終わりの 1 字形の前まで合う GSUB",
            "照らす字形 1 つに 1 歩を数える（歩数の頭打ちで止まる）",
        ),
    ];
    // 小さい版は、ファズの種と同じ大きさ。計画の頭打ちに当たるには、並びの長さが要る
    let sized = |name: &str| match size {
        Size::Full => 1000,
        Size::Small if ["shared-features", "repeated-feature"].contains(&name) => 1000,
        // 1 字だけの文（font-gsub-doubling-short）でも、字形の数の頭打ち（1,056）を超える段の数
        Size::Small if name == "doubling" => 12,
        // 副表の数の頭打ち（64 個）を超える数
        Size::Small if name == "wide-kern" => 100,
        Size::Small => hostile::SMALL.iter().find(|s| s.0 == name).expect("爆弾の名前").1,
    };
    let mut full = if size == Size::Full { hostile::bombs(1000) } else { Vec::new() };
    let (mut short, mut plans) = (None, None);
    for (from, name, params, look) in NOTES {
        let mut all = if size == Size::Full { std::mem::take(&mut full) } else { hostile::bombs(sized(from)) };
        let at = all.iter().position(|b| b.0 == from).expect("爆弾の名前");
        let (_, font, text) = all.swap_remove(at);
        // many-subtables は 1 歩が重く、6,000 字では頭打ちより先に、見積もりの段の手間の上限（2^28）を超える
        let (count, length) = match from {
            "many-subtables" => ("3,000", size.of(3000, 60)),
            // 小さい版も、鎖のたどりを再帰で書くとスタックがあふれる深さ
            "cursive-swing" => ("6,000", size.of(6000, 3000)),
            // 規則の終わりまで照らす長さ
            "long-rules" => ("6,000", size.of(6000, 120)),
            _ => ("6,000", size.of(6000, 60)),
        };
        if size == Size::Full {
            full = all;
        }
        let glyphs = usize::from(crate::font_gen::ot::random::GLYPHS);
        let font = named(boxes(font, glyphs)).build();
        // 1 つの基本の字に連なる長い鎖は、切らずに伸ばす。ほかは同じ文をくり返す
        let text: String = match from {
            "mark-chain" => format!("a{}", "c".repeat(length - 1)),
            "far-pairs" => format!("a{}b", "c".repeat(length - 2)),
            _ => text.chars().cycle().take(length).collect(),
        };
        match from {
            "doubling" => short = Some(font.clone()),
            "shared-features" => plans = Some(font.clone()),
            _ => {}
        }
        let params = format!("400×200・{count} 字の text 1 つ・{params}");
        // この 3 つは、1 字の歩数が頭打ち（1,024）に届かない
        let expect =
            if ["far-pairs", "one-cluster", "wide-kern"].contains(&from) { Expect::Draw } else { Expect::Capped };
        out.push(one(name, &params, expect, look, page("", &[text]), font));
    }
    // 歩数は字の数の 2 乗で増えるので、小さい版も頭打ち（1 字 1,024）に届く長さにする
    let (long, rings) = (size.of(6000, 1200), size.of(6000, 4800));
    let glyphs = crate::font_gen::ot::random::GLYPHS;
    let font = ring().tables(short_font(&['a', 'b', 'c', 'd', 'e'], glyphs));
    out.push(one(
        "font-gpos-ring",
        "400×200・6,000 字の text 2 つ・結びが輪になる筆記体のつなぎと記号（1 つの輪の上に長い記号の並び・輪がたくさん）",
        Expect::Capped,
        "輪のたどりが終わる・歩数の頭打ち",
        page("", &[format!("abc{}", "e".repeat(long - 3)), "abce".repeat(rings / 4)]),
        named(boxes(font, usize::from(glyphs))).build(),
    ));
    // 1 つの lookup だけの、頭打ちに当たらない鎖（当たると、途中で止まって鎖が短い）と、可変の条件だけの計画
    let base = |lookup: Lookup| Spec {
        gdef: Some(GdefSpec { classes: Some(Classes::of(&[(3, 3)])), ..GdefSpec::default() }),
        gpos: Some(LayoutSpec::simple(&[(*b"mark", vec![0])], vec![lookup])),
        ..Spec::default()
    };
    let ends = |g: u16| (g, Some(Anchor::new(1, 2)), Some(Anchor::new(30, 40)));
    let chain = Lookup { flag: 1, ..Lookup::new(3, vec![Sub::Cursive(vec![ends(1), ends(2)])]) };
    let few = (0..200).map(|k| Lookup { flag: k % 2, ..chain.clone() }).collect();
    let few = LayoutSpec::simple(&[(*b"mark", (0..200).collect())], few);
    let swings = Spec { gpos: Some(few), ..Spec::default() };
    let marks = Sub::Marks(1, vec![(3, 0, Anchor::new(1, 1))], vec![(1, vec![Some(Anchor::new(5, 5))])]);
    // 可変の条件は 1 行が約 3 歩
    let row = |k: u16| VariationRow {
        conditions: vec![(0, -16384, 16384), (1, i16::try_from(k).expect("小さい") + 1, 0)],
        swaps: vec![(0, vec![1])],
    };
    let swap = Lookup::new(1, vec![Sub::Single(vec![(1, 2)])]);
    let mut rows = LayoutSpec::simple(&[(*b"liga", vec![0])], vec![swap; 2]);
    rows.variations = (0..9000).map(row).collect();
    let axes = [*b"AAAA", *b"BBBB"].map(|t| (t, [-1 << 16, 0, 1 << 16]));
    let plain = || short_font(&['a', 'b', 'c', 'd', 'e'], glyphs);
    for (name, params, expect, look, font, text) in [
        (
            "font-gpos-cursive-chain",
            "400×200・6,000 字の text 1 つ・全部の字が 1 本の鎖になる筆記体のつなぎの lookup 1 つ（右から左の旗）",
            Expect::Draw,
            "位置を足す仕上げの、深さ 5,999 の鎖を再帰しない。小さいスタック（128 KiB）で組んで見る",
            base(chain).tables(plain()),
            // 鎖の深さが要るので、小さい版も同じ長さ
            "ab".repeat(3000),
        ),
        (
            "font-gpos-cursive-few",
            "400×200・font-gpos-cursive-swing と同じ文と、向きが行き来するつなぎの lookup 200 個（歩数の頭打ちに届かない数）",
            Expect::Draw,
            "根の移し替えのたどりを、歩数に数える。歩数で見る（6,000 字で約 479 万。数えなければ約 360 万）",
            swings.tables(plain()),
            "ab".repeat(size.of(3000, 1500)),
        ),
        (
            "font-gpos-mark-chain-once",
            "400×200・1 つの基本の字に連なる記号 5,999 個と、記号の位置の lookup 1 つ",
            Expect::Draw,
            "基本の字までさかのぼる手間が 2 乗にならない（約 18,000 歩。記号ごとに頭までさかのぼれば、歩数の頭打ちに当たる）",
            base(Lookup::new(4, vec![marks])).tables(plain()),
            // 2 乗（字の数の 2 乗の半分）が頭打ち（1 字 1,024）を超える長さ
            format!("a{}", "c".repeat(size.of(6000, 3000) - 1)),
        ),
        (
            "font-gsub-variations",
            "400×200・1 万字の text 1 つ・feature 1 つ・lookup 1 つに、可変の条件 9,000 行の GSUB",
            Expect::Capped,
            "可変の条件も、計画の仕事の頭打ちに数える（数えなければ、計画は数歩で終わる）",
            Spec { gsub: Some(rows), ..Spec::default() }.tables(plain()).table(b"fvar", fvar(&axes, &[])),
            "a".repeat(size.of(10_000, 60)),
        ),
    ] {
        let font = named(boxes(font, usize::from(glyphs))).build();
        out.push(one(name, params, expect, look, page("", &[text]), font));
    }
    let length = size.of(6000, 60);
    // 頭打ちには字の数に依らない分があるので、短い文を並べた方が字あたりは重い
    out.push(one(
        "font-gsub-doubling-short",
        "400×200・1 字の text × 1 万（どれも違う大きさ）・font-gsub-doubling と同じ書体",
        Expect::Either,
        "頭打ちの、字の数に依らない分 × 文の数（1/100 px に切った大きさを覚えの鍵にするなら 1,000 組）。組ごとに数えれば上限の約 4 倍で断る。描けたら、組の数えの漏れを疑う",
        page("", &[]).replace(
            "</svg>",
            &format!(
                "{}</svg>",
                each(size.of(10_000, 20), |i| format!(
                    "<text x=\"{}\" y=\"{}\" font-size=\"{}.{:03}\">a</text>\n",
                    i % 40 * 10,
                    10 + i / 1000 * 20,
                    8 + i / 1000,
                    i % 1000
                ))
            ),
        ),
        short.expect("doubling の書体"),
    ));
    out.push(one(
        "font-gsub-plans-10000",
        "400×200・1 字の text × 1 万（font-feature-settings の札 2 つの値の組がどれも違う）・font-gsub-shared-features と同じ書体",
        Expect::Either,
        "当てはめの計画の手間（1 つが頭打ちまで） × 区切りの鍵の数。上限の約 8 倍で断る。描けたら、計画の数えの漏れを疑う",
        page("", &[]).replace(
            "</svg>",
            &format!(
                "{}</svg>",
                each(size.of(10_000, 5), |i| format!(
                    "<text x=\"{}\" y=\"{}\" style=\"font-feature-settings:'ss01' {},'ss02' {}\">a</text>\n",
                    i % 40 * 10,
                    10 + i / 1000 * 20,
                    // 値は下の 8 桁しか効かない（ADR-237 (6)）ので、2 つの札で分ける
                    1 + i % 100,
                    1 + i / 100,
                ))
            ),
        ),
        plans.expect("shared-features の書体"),
    ));
    // 同じ字の組を 1 つにする合字を重ねて、全部の字を 1 つのまとまりにする。`letter-spacing` で切れない feature（`ccmp`）に付ける
    let list = |f: &dyn Fn(usize) -> usize| each(length, |k| format!("{} ", f(k)));
    let pair = Lookup::new(4, vec![Sub::Ligatures(vec![(1, vec![(1, vec![1])])])]);
    let steps = size.of(13, 6);
    let gsub = LayoutSpec::simple(&[(*b"ccmp", (0..steps).collect())], vec![pair; usize::from(steps)]);
    let spec = Spec { gsub: Some(gsub), ..Spec::default() };
    let font = spec.tables(short_font(&['a', 'b', 'c', 'd', 'e'], glyphs));
    let many = "a".repeat(length);
    let lines = [
        format!("x=\"{}\" y=\"30\"", list(&|k| k % 400).trim_end()),
        format!("rotate=\"{}\" y=\"65\"", list(&|k| k % 360).trim_end()),
        format!("dx=\"{}\" y=\"100\"", list(&|k| k % 2).trim_end()),
        "letter-spacing=\"1\" y=\"135\"".to_string(),
        "textLength=\"400\" lengthAdjust=\"spacingAndGlyphs\" y=\"170\"".to_string(),
    ];
    let lines = lines.iter().map(|a| format!("<text {a}>{many}</text>\n")).collect::<String>();
    out.push(one(
        "font-gsub-cluster-positions",
        "400×200・6,000 字の text 5 つ（字ごとの x・字ごとの rotate・字ごとの dx・letter-spacing・textLength）・組の合字を 13 段重ねて全部の字を 1 つのまとまりにする GSUB（ccmp）",
        Expect::Draw,
        "まとまりの途中の字の位置を探す手間と、まとまりを合わせる手間が 2 乗にならない（x の行は、合字をどの字の前でもほどく）。数えた手間で見る（組版は 5 つ合わせて上限の約 1.2%。2 乗でも約 9,000 万で、描ける）",
        page("", &[]).replace("</svg>", &format!("{lines}</svg>")),
        named(boxes(font, usize::from(glyphs))).build(),
    ));
    // どの遷移も、置き換えも印も付けずに留まる（行き先が 0 だけの表は、始めに丸ごと飛ばされる）
    let quiet = aat::Machine {
        classes: 5,
        glyphs: vec![(3, 4)],
        form: 6,
        states: vec![vec![0, 0, 0, 0, 1]; 2],
        entries: vec![(0, 0, vec![0xffff; 2]), (1, 0x4000, vec![0xffff; 2])],
    };
    let swap = aat::lookup(6, &[(3, 3)], 2, aat::RANDOM_GLYPHS);
    let quiet = vec![(1, 1, aat::contextual(&quiet, &[swap], aat::RANDOM_GLYPHS))];
    let quiet = aat::morx(&[aat::Chain { default: 1, features: vec![], subtables: quiet }]);
    const STUCK: [(&str, &str, &str, &[u8; 4], &str); 7] = [
        (
            "",
            "font-morx-stuck-quiet",
            "何もせずに同じ字形に留まり続ける morx の文脈の副表",
            b"morx",
            "留まる遷移そのものの歩数（数えなければ組版が終わらない。機械を回す所は morx・kerx・kern で同じ）",
        ),
        (
            "stuck-morx",
            "font-morx-stuck",
            "同じ字形に留まり続ける morx の文脈の副表",
            b"morx",
            "歩数の頭打ち（留まるたびの置き換えも歩数を使うので、留まる遷移の数え漏れは font-morx-stuck-quiet で見る。ほかの -stuck も同じ）",
        ),
        (
            "stuck-replaced",
            "font-morx-stuck-replacing",
            "留まりながら、字形を次々に新しい番号にする morx の文脈の副表",
            b"morx",
            "歩数の頭打ち。置き換わった字形の並びの伸びは、数えた確保の山で見る（約 0.23 MB。同じ字形を重ねて持てば約 13 MB）",
        ),
        (
            "stuck-ligature",
            "font-morx-stuck-ligature",
            "同じ字形に留まり続ける morx の合字の副表",
            b"morx",
            "歩数の頭打ち",
        ),
        (
            "chains",
            "font-morx-chains",
            "副表のない鎖 200 本の morx",
            b"morx",
            "鎖の数の歩数。歩数で見る（数えなくても描ける）",
        ),
        ("stuck-kerx", "font-kerx-stuck", "同じ字形に留まり続ける kerx の副表", b"kerx", "歩数の頭打ち"),
        ("stuck-kern", "font-kern-stuck", "同じ字形に留まり続ける Apple の kern の副表", b"kern", "歩数の頭打ち"),
    ];
    let seeds = aat::seeds();
    for (from, name, params, tag, look) in STUCK {
        let table = if from.is_empty() {
            quiet.clone()
        } else {
            let seed = &seeds.iter().find(|s| s.0 == from).expect("種の名前").1;
            table_of(aat::Case::read(seed).expect("種の形").font, tag).expect("種の表").to_vec()
        };
        let glyphs = aat::RANDOM_GLYPHS;
        let font = named(boxes(aat::letters(glyphs), usize::from(glyphs))).table(tag, table).build();
        let text: String = ('A'..='L').cycle().take(length).collect();
        let params = format!("400×200・6,000 字の text 1 つ・{params}");
        let expect = if from == "chains" { Expect::Draw } else { Expect::Capped };
        out.push(one(name, &params, expect, look, page("", &[text]), font));
    }
}

/// 輪郭：1 字形の手間・巨大な座標・点の数だけ多い字形。
fn outlines(size: Size, out: &mut Vec<Input>) {
    let none = [0; 4];
    let length = size.of(10_000, 40);
    let text = |c: &str| [c.repeat(length / c.len())];
    let square = simple(&[SQUARE]);

    // upem 16 で ±32,767 の座標（1 em の 2,048 倍）
    let far: &[_] = &[(-32767, -32767, true), (0, -32767, true), (32767, -32767, true), (32767, 0, true)];
    let far = [far, &[(32767, 32767, true), (0, 32767, true), (-32767, 32767, true), (-32767, 0, true)]].concat();
    // 左の余白も箱の左の端に合わせる（合わせないと、横は 0 から始まる箱に動く）。送りは 0（送ると、後ろの字は右の外に出る）
    let huge = FontBuilder::new(16, &[(8, 0), (0, -32767), (8, 0)]);
    let huge = named(huge.with_glyf(&[vec![], simple(&[&far]), square.clone()], true)).table(b"cmap", latin(3)).build();
    // 字の型に寄せるのは 256 px までなので、1000 は 1 字ずつのパスの道、256 と 20 は型の箱の大きさで外れる
    for (px, name, params) in [
        (
            "1000",
            "font-huge-glyphs",
            "400×200・upem 16 で座標 ±32,767（1 em の 2,048 倍）の四角の字 × 1 万・大きさ 1000",
        ),
        ("256", "font-huge-glyphs-256", "同じ字 × 1 万・大きさ 256（1 字の箱は ±52 万 px）"),
        ("20", "font-huge-glyphs-20", "同じ字 × 1 万・大きさ 20（1 字の箱は ±4 万 px）"),
    ] {
        out.push(one(
            name,
            params,
            Expect::Either,
            "座標のあふれ・字の型の箱の大きさの上限（どの字も全面を覆う）。正しければ描けるはず（1 字ずつの path に替えて、描く手間が上限 2^33 の約 47%）。断ったら、大きすぎる箱を字の型に寄せていないかを見る",
            page("fill-opacity=\".01\"", &text("A")).replace("font-size=\"20\"", &format!("font-size=\"{px}\"")),
            huge.clone(),
        ));
    }
    // 描く座標の箱（±2^22）の境を、字の原点と、±524,272 px の字の箱の端がまたぐ所
    // 境のほかに、位置を 1/256 px と 1/64 px の 32 ビットの整数で持つと、ちょうど 1 周して図の中に戻る所
    let edges = [4_194_304i32, 4_194_304 - 524_272, 4_194_304 + 524_272, 1 << 24, 1 << 26];
    let spots: Vec<i32> =
        edges.iter().flat_map(|e| (-2..=2).flat_map(move |d| [e + d * 8, -(e + d * 8), e + d, -(e + d)])).collect();
    let far = each(size.of(10_000, 4 * spots.len()), |i| {
        let (at, c) = (spots[i / 2 % spots.len()], ["A", "B"][i / 2 / spots.len() % 2]);
        let (x, y) = if i % 2 == 0 { (at, 100) } else { (200, at) };
        format!("<text x=\"{x}\" y=\"{y}\">{c}</text>\n")
    });
    out.push(one(
        "font-far-positions",
        "400×200・同じ書体の大きさ 256 の字 1 つの text × 1 万・x か y が ±2^22 の境と、字の箱の端がその境に掛かる所と、±2^24・±2^26",
        Expect::Either,
        "ずらしのあふれ・ずらしたあとの箱の境（±2^22）。どれも図の外なので、絵は空のまま（絵で見る。箱を確かめずに 32 ビットの整数へ移してあふれると、1/256 px なら 2^24、1/64 px なら 2^26 の字が図の中に現れる。境の 1 つずれは、絵には出ない）",
        super::document(400, 200, &format!("'{FAMILY}'"), "font-size=\"256\" fill-opacity=\".01\"", &far),
        huge,
    ));

    // A は自分を、B と C は互いを部品にする
    let loops = [
        vec![],
        composite(none, &[Part::at(4, 10, 0), Part::at(1, 20, 0)]),
        composite(none, &[Part::at(4, 10, 0), Part::at(3, 20, 0)]),
        composite(none, &[Part::at(4, 10, 0), Part::at(2, 20, 0)]),
        square.clone(),
    ];
    out.push(one(
        "font-glyf-self",
        "400×200・自分を部品にする複合の字形と、互いを部品にする 2 つの複合の字形・1 万字",
        Expect::NoOutline,
        "部品の輪・再帰しない。入れ子の深さの頭打ちは、1 字形の輪郭の手間で見る（約 6,500。なければ部品の数の頭打ちで止まるまで、約 16 万）",
        page("", &text("ABCD")),
        lettered(1000, &loops).build(),
    ));

    // k 番が k + 1 番を 2 つ使う：置く部品は 2 の冪で増える
    let depth = 15u16;
    let doubling: Vec<Vec<u8>> = (0..=depth + 1)
        .map(|k| match k {
            0 => vec![],
            k if k > depth => vec![],
            k => composite(none, &[Part::at(k + 1, 1, 0), Part::at(k + 1, 0, 1)]),
        })
        .collect();
    out.push(one(
        "font-glyf-doubling",
        "400×200・下の字形を 2 つずつ部品にする 15 段の複合の字形（2^15 個。いちばん下は空）・1 万字",
        Expect::NoOutline,
        "部品の数の上限（いちばん下の字形は空なので、点の数の上限では止まらない）",
        page("", &text("A")),
        lettered(1000, &doubling).build(),
    ));

    // 10 段の副手続きが、下の段を 20 回ずつ呼ぶ。いちばん下は何も描かない（線の数の上限に隠れない）
    let subrs: Vec<String> = (0..10)
        .map(|k| if k == 9 { "return".into() } else { format!("{} callsubr ", k - 106).repeat(20) + "return" })
        .collect();
    let subrs: Vec<&str> = subrs.iter().map(String::as_str).collect();
    let calls = Cff::new(&["endchar", "0 0 rmoveto -107 callsubr endchar"]).subrs(0, &subrs);
    let calls = FontBuilder::new(1000, &[(500, 0); 2]).with_cff(&calls).table(b"cmap", latin(2));
    out.push(one(
        "font-cff-calls",
        "400×200・下の段を 20 回ずつ呼ぶ副手続き 10 段の CFF（20^9 回。何も描かない）・1 万字",
        Expect::NoOutline,
        "命令の数の上限（呼び出しと戻りも数える。描く命令だけを数えれば終わらない）",
        page("", &text("A")),
        named(calls).build(),
    ));

    // 2 バイトで 256 点の旗のくり返し
    let many = |n: usize| simple(&[&vec![(0, 0, true); n]]);
    let points = 65_535;
    out.push(one(
        "font-glyf-flags",
        "400×200・旗のくり返しだけで 65,535 点を持つ（512 バイトの）字形・1 万字",
        Expect::Draw,
        "点の数の上限の内の、中身の小さい字形の確保と、輪郭を読む手間（全部の点が同じ所にあり、塗るものはない）。字の型で、読むのは 1 度だけ（字ごとに読めば、木を作る手間の上限 2^31 の約 9 倍で断る）",
        page("", &text("A")),
        lettered(1000, &[vec![], many(points)]).build(),
    ));

    let twice = composite(none, &[Part::at(2, 0, 0), Part::at(2, 10, 0)]);
    out.push(one(
        "font-glyf-points",
        "400×200・65,535 点の字形を 2 つ部品にする複合の字形・1 万字",
        Expect::NoOutline,
        "点の数の上限（部品を合わせて 65,536）",
        page("", &text("A")),
        lettered(1000, &[vec![], twice, many(points)]).build(),
    ));

    // 1 点だけを動かす（残りの点は間を埋める）組。組ごとに字形の点の数だけ差分に数えるので、16 個で頭打ち（2^20）を超える
    let axis = [(*b"wght", [100 << 16, 400 << 16, 900 << 16])];
    for (tuples, name, params, expect, look) in [
        (
            size.of(4095u16, 40),
            "font-gvar-tuples",
            "400×200・65,535 点の字形の 1 点だけを動かす（ほかの点は間を埋める）組 4,095 個の gvar・太さ 900 の 1 万字",
            Expect::NoOutline,
            "差分の数の頭打ち（組の数 × 点の数）。送りも同じ重さなので、断ったら、字形ごとに 1 度だけ聞いているかを見る",
        ),
        (
            15,
            "font-gvar-heavy",
            "同じ字形の、組 15 個の gvar（差分の数の頭打ちのすぐ下）・太さ 900 の 1 万字",
            Expect::Draw,
            "差分の数の頭打ちのすぐ下（1 字形の手間は、上限 2^26 の約 3 割。全部の点が同じ所にあり、塗るものはない）。字の型で、読むのは 1 度だけ（字ごとに読めば断る）。HVAR がないので送りも同じ重さで、字形ごとに 1 度だけ聞く（字ごとに聞けば、見積もりの段の上限 2^28 の約 670 倍で断る）",
        ),
    ] {
        let font = lettered(1000, &[vec![], many(points)]).table(b"fvar", fvar(&axis, &[]));
        let font = font.table(b"gvar", gvar_tuples(tuples)).build();
        out.push(one(name, params, expect, look, page("font-weight=\"900\"", &text("A")), font));
    }

    // 1 字形の手間がいちばん大きい CFF（単位 G の `heaviest` と同じ命令）
    for (kind, name, params) in [
        ("curves", "font-cff-curves", "400×200・命令の数の上限まで曲線を描く CFF の字形・1 万字"),
        ("rolls", "font-cff-rolls", "400×200・積み上げを回す命令を重ねた CFF の字形・1 万字"),
    ] {
        out.push(one(
            name,
            params,
            Expect::Draw,
            "命令の数の頭打ちの近く（1 字形の手間は、上限 2^25 の 3〜6%）。字の型で、読むのは 1 度だけ（字ごとに読めば、木を作る手間の上限 2^31 の約 4 倍・9 倍で断る）",
            page("", &text("A")),
            named(FontBuilder::new(1000, &[(500, 0); 2]).with_cff(&heavy_cff(kind)).table(b"cmap", latin(2))).build(),
        ));
    }
    // 太字と斜体のない書体なので、太らせと傾けを合成する
    out.push(one(
        "font-cff-curves-bold",
        "400×200・font-cff-curves と同じ書体の、太字の斜体の 1 万字（合成の太字と傾き）",
        Expect::Draw,
        "重い輪郭の太らせ（線の外形）の手間と、太らせた点の数。字の型ごとに 1 度なら、位相が 4 通りでも、計画の手間の上限 2^32 の約 3% で描ける。字ごとに太らせれば断る。太らせた分の数え漏れは、数えた計画の手間で見る（path に替えて、1 つの型で塗りだけは約 530 万・線の外形を足すと約 3,100 万）",
        page("font-weight=\"700\" font-style=\"italic\"", &text("A")),
        named(FontBuilder::new(1000, &[(500, 0); 2]).with_cff(&heavy_cff("curves")).table(b"cmap", latin(2))).build(),
    ));
    out.push(one(
        "font-var-regions",
        "400×200・軸 64 本・領域 2,048 個の HVAR と GDEF の可変の書体・太さの座標がどれも違う 100 字の tspan 1,000 個",
        Expect::Either,
        "座標の組ごとの領域の重み（領域 × 軸）の数え漏れ。重みは GDEF（組版）と HVAR（送り）の 2 つで、1 組が約 105 万ずつなので、正しければ見積もりの段の上限 2^28 の約 7.8 倍で断る。描けたら、両方の漏れを疑う。片方だけの漏れと、送りの差分（1 回に約 8,200）の漏れは、断るかどうかに出ないので、数えた手間で見る。送りを字形ごとに 1 度だけ聞くことは font-gvar-heavy で見る",
        page(
            "",
            &[each(size.of(1000, 10), |i| {
                format!(
                    "<tspan x=\"4\" style=\"font-variation-settings:'wght' {}.{:03}\">{}</tspan>\n",
                    400 + i / 2,
                    i % 2 * 500,
                    "A".repeat(100)
                )
            })],
        ),
        var_regions(size.of(2048, 64)),
    ));
    let chars = size.of(4000u16, 20);
    let turned = heavy_composites(chars);
    let distinct: String = (0..chars).map(|k| char::from_u32(0x4e00 + u32::from(k)).expect("漢字")).collect();
    out.push(one(
        "font-glyf-turned-each",
        "400×200・65,536 点を行列で 14 段くり返し変形する字形を、別々の字 4,000 個の部品にする（1 字の輪郭の手間が約 670 万：上限の約 2 割）",
        Expect::Either,
        "1 字形の手間 × 別々の字の数（中身は共有なので、書体は小さい）。字ごとに数えれば必ず断る。描けたら、数えの漏れを疑う",
        page("", &[distinct]),
        turned,
    ));
}

/// `wght` の端で、点 0 だけを動かす組を `tuples` 個持つ `gvar`（字形は 2 つ。1 番だけに組がある）。
fn gvar_tuples(tuples: u16) -> Vec<u8> {
    // 組ごと：動かす点は 1 つ（0 番）、x に 1、y に 0
    let data = [1, 0, 0, 0, 1, 0x80];
    let count = usize::from(tuples);
    let mut glyph = Be::new().u16(tuples).u16(u16::try_from(4 + count * 4).expect("位置"));
    for _ in 0..tuples {
        // 共有の頂点 0 番・自分の点の並び
        glyph = glyph.u16(u16::try_from(data.len()).expect("小さい")).u16(0x2000);
    }
    let glyph = data.iter().copied().cycle().take(count * data.len()).fold(glyph, Be::u8).pad4();
    let offsets = 20 + 3 * 4;
    let mut b = Be::new().u16(1).u16(0).u16(1).u16(1).u32(offsets).u16(2).u16(1).u32(offsets + 4);
    for at in [0, 0, glyph.len()] {
        b = b.u32(u32::try_from(at).expect("位置"));
    }
    // 共有の頂点（1.0）と詰め物、字形の中身
    b.i16(1 << 14).u16(0).bytes(&glyph.0).0
}

/// 軸 64 本（1 本目が `wght`）と、`wght` だけに効く `regions` 個の領域を持つ `HVAR` と `GDEF` の書体（字形は 2 つ）。
fn var_regions(regions: u16) -> Vec<u8> {
    const D: i16 = 1 << 14;
    let axes: Vec<([u8; 4], [i32; 3])> = (0..64u8)
        .map(|k| {
            (
                if k == 0 { *b"wght" } else { [b'X', b'0', b'0' + k / 10, b'0' + k % 10] },
                [100 << 16, 400 << 16, 900 << 16],
            )
        })
        .collect();
    // 頂点が 0 の軸は重みを変えないが、1 本ずつ見る
    let region = |k: u16| {
        let mut r = vec![[0; 3]; 64];
        r[0] = [0, D - i16::try_from(k).expect("小さい"), D];
        r
    };
    let list: Vec<_> = (0..regions).map(region).collect();
    let rows = vec![vec![1; usize::from(regions)]; 2];
    let store = var_store(64, &list, &[VarData { long: false, words: 0, regions: (0..regions).collect(), rows }]);
    lettered(1000, &[vec![], simple(&[SQUARE])])
        .table(b"fvar", fvar(&axes, &[]))
        .table(b"HVAR", hvar(&store))
        .table(b"GDEF", gdef_with_store(&store))
        .build()
}

/// 命令の数の上限の近くまで回す CFF の字形 1 つ（1 番）。
fn heavy_cff(kind: &str) -> Cff {
    let fill = |text: &str, n: usize| charstring(text).repeat(n);
    let heavy = match kind {
        // 行って戻る組なので、1 em の内に収まる（字の型に寄る）
        "curves" => {
            let there = (1..=24).map(|k| format!("{k} ")).collect::<String>() + "hvcurveto ";
            let back = (1..=24).map(|k| format!("-{k} ")).collect::<String>() + "hvcurveto";
            fill(&(there + &back), 1_300)
        }
        _ => [fill(&"1 ".repeat(46), 1), fill("46 1 roll", 21_000)].concat(),
    };
    Cff { chars: vec![charstring("endchar"), heavy], ..Cff::new(&[]) }
}

/// U+4E00 からの `chars` 個の字が、どれも、65,536 点を 14 段くり返し変形する字形を部品にする書体。
fn heavy_composites(chars: u16) -> Vec<u8> {
    let points = 65_536usize;
    let turn = |to: u16| composite([0; 4], &[Part::at(to, 1, 2).matrix(&[-12000, 9000, 8000, 16000])]);
    let mut glyphs = vec![vec![]];
    glyphs.extend((1..15).map(|k| turn(k + 1)));
    let mut last = Be::new().i16(1).zeros(8).u16(0xffff).u16(0).zeros(points);
    last = (0..2 * points).fold(last, |b, k| b.i16(if k % 2 == 0 { 100 } else { -100 }));
    glyphs.push(last.0);
    glyphs.extend((0..chars).map(|k| composite([0; 4], &[Part::at(1, i32::from(k % 100), 0)])));
    let font = FontBuilder::new(1000, &vec![(500, 0); glyphs.len()]).with_glyf(&glyphs, true);
    let last = 0x4e00 + u32::from(chars) - 1;
    named(font).table(b"cmap", cmap(&[(3, 10, cmap12(12, &[[0x4e00, last, 16]]))])).build()
}

/// 数だけ大きい表。
fn lies(size: Size, out: &mut Vec<Input>) {
    let square = simple(&[SQUARE]);
    let glyphs = [vec![], square.clone(), square.clone(), square];
    let plain = || lettered(1000, &glyphs);
    let text = || page("", &["ABC".repeat(size.of(100, 3)), "A\u{fe00}B\u{fe00}C\u{e0100}".repeat(size.of(50, 2))]);
    let mut put = |name, params, look, font: Vec<u8>| {
        // 字形の位置か、字形の書体の番号が引けない 2 つは、字形が壊れる
        let broken = ["font-loca-reversed", "font-cff-fdselect"].contains(&name);
        let expect = match name {
            "font-cmap13-all" => Expect::Draw,
            _ if broken => Expect::NoOutline,
            _ => Expect::Ignored,
        };
        out.push(one(name, params, expect, look, text(), font));
    };
    let mut groups = cmap12(12, &[[0x41, 0x43, 1]]);
    groups[12..16].copy_from_slice(&u32::MAX.to_be_bytes());
    put(
        "font-cmap12-count",
        "400×200・群の数が 2^32−1 の cmap の形 12（本当の群は 1 つ）",
        "表の数で確保しない・長さの内だけを読む",
        plain().table(b"cmap", cmap(&[(3, 10, groups)])).build(),
    );
    put(
        "font-cmap13-all",
        "400×200・全部の字（U+0000〜10FFFF）を 1 つの字形に当てる cmap の形 13",
        "嘘ではない正しい表：名指しなら全部の字を 1 つの字形の箱で描く（代わりの書体には使わない）。持つ字の範囲を 1 字ずつ数えない",
        plain().table(b"cmap", cmap(&[(3, 10, cmap12(13, &[[0, 0x10_ffff, 1]]))])).build(),
    );
    let loca = [0, u32::MAX - 40, u32::MAX, 20, 0].iter().fold(Be::new(), |b, &v| b.u32(v)).0;
    put(
        "font-loca-reversed",
        "400×200・A は表の外を指し、B と C は位置が逆順の loca",
        "範囲の外・長さが負の字形を空にする",
        plain().table(b"loca", loca).build(),
    );
    // 形 3 の FDSelect：範囲の数が 65,535、本当の範囲は 1 つ
    let select = Be::new().u8(3).u16(u16::MAX).u16(0).u8(0).u16(4).0;
    let shape = "100 100 rmoveto 300 hlineto 300 vlineto -300 hlineto endchar";
    let cid = Cff { select: Some(select), ..Cff::new(&["endchar", shape, shape, shape]) };
    put(
        "font-cff-fdselect",
        "400×200・範囲の数が 65,535 の FDSelect（本当の範囲は 1 つ）を持つ CID の CFF",
        "表の数で確保しない。1 字形の輪郭の手間で見る（約 200。数のとおり積めば約 34 万）",
        named(FontBuilder::new(1000, &[(500, 0); 4]).with_cff(&cid)).table(b"cmap", latin(4)).build(),
    );
    let mut selectors = cmap14(&[Selector { selector: 0xfe00, defaults: vec![(0x41, 0)], glyphs: vec![(0x42, 3)] }]);
    selectors[6..10].copy_from_slice(&u32::MAX.to_be_bytes());
    put(
        "font-cmap14-count",
        "400×200・異体字セレクタの数が 2^32−1 の cmap の形 14（本当は 1 つ）",
        "表の数で確保しない・長さの内だけを引く（二分して探すので、本物の組も引けず、どの字も異体字なしで描く）",
        plain().table(b"cmap", cmap(&[(0, 5, selectors), (3, 10, cmap12(12, &[[0x41, 0x43, 1]]))])).build(),
    );
    let mut strikes = sbix(4, &[vec![2]]);
    strikes[4..8].copy_from_slice(&u32::MAX.to_be_bytes());
    put(
        "font-sbix-strikes",
        "400×200・大きさの組の数が 2^32−1 の sbix（本当の組は 1 つ）",
        "表の数で確保しない・絵のある字形の調べ（絵のある B と、表の後ろの語を組の位置と読んで絵があると見える A は、持たない字と数えてほかの書体を探す）",
        plain().table(b"sbix", strikes).build(),
    );
}

/// 索引を作る手間・名前・書体の数。
fn sets(size: Size, out: &mut Vec<Input>) {
    let plain = || named_font(FAMILY, "Regular", 400);
    let text = || page("", &["ABC".into()]);
    let mut put = |name, params: &str, expect, look, svg, fonts| {
        out.push(Input { name, params: params.into(), expect, look, svg, fonts });
    };
    let good = || named(boxes(plain(), 4)).build();
    put(
        "font-cmap4-overlap",
        "400×200・どれも U+0000〜FFFF を持つと言う区切り 8,000 個の cmap の形 4（言うとおりなら約 5 億字）と、ふつうの書体",
        Expect::Draw,
        "索引を作る手間（重なった区切りの字を 1 度しか引かない。計画 §4 は「その書体だけ飛ばす」と書くが、1 度なら頭打ちに届かないので、飛ばさずに描く）",
        text(),
        vec![boxes(plain(), 4).table(b"cmap", cmap4_bomb(size.of(8000, 200))).build(), good()],
    );
    let groups: Vec<[u32; 3]> = (0..70_000).map(|k| [2 * k, 2 * k, 1]).collect();
    let sparse = plain().table(b"cmap", cmap(&[(3, 10, cmap12(12, &groups))])).build();
    // 続いた群は持つ字の範囲が 1 つになるので、範囲の数の頭打ちには当たらない
    let joined: Vec<[u32; 3]> = (0..500_000).map(|k| [k, k, 1]).collect();
    let joined = || plain().table(b"cmap", cmap(&[(3, 10, cmap12(12, &joined))])).build();
    put(
        "font-cmap12-ranges",
        "400×200・cmap の形 12 の 2 書体（1 字ずつの続いた群 50 万個と、1 字おきの群 7 万個）と、ふつうの書体",
        Expect::Skipped,
        "書体ごとの頭打ち（50 万個は索引の歩数 2^18、7 万個は持つ字の範囲の数 65,536）",
        text(),
        if size == Size::Full { vec![joined(), sparse, good()] } else { vec![sparse, good()] },
    );
    // 名前の中身は、どれも記録の並びの頭から（数と、`k` 番の長さ）
    let names = |n: u16, len: &dyn Fn(u16) -> u16| {
        let head = Be::new().u16(0).u16(n).u16(6);
        let table = (0..n).fold(head, |b, k| b.u16(3).u16(1).u16(0x409).u16(1).u16(len(k)).u16(0));
        // 中身が表の外に出ると、頭打ちの前に、壊れた記録として飛ばされる
        plain().table(b"name", table.zeros(0x800).0).build()
    };
    for (name, params, look, font) in [
        (
            "font-name-records",
            "400×200・同じ 65,534 バイトを 60,000 回指す名前の表（約 4 GB 分）と、ふつうの書体",
            "名前の中身を、言うとおりの長さだけ読まない（長さの頭打ちと歩数の頭打ちのどちらでも飛ばす。長さだけは font-name-long）",
            names(size.of(60_000, 300), &|_| size.of(0xfffe, 0x800)),
        ),
        (
            "font-name-long",
            "400×200・同じ 2,048 バイトを 4 回指す名前の表と、ふつうの書体",
            "1 つの名前の長さの頭打ち（1,024 バイト。歩数の頭打ちには届かない）",
            names(4, &|_| 0x800),
        ),
        (
            "font-name-same",
            "400×200・同じ 1,024 バイトの名前を 60,000 回指す名前の表と、ふつうの書体",
            "名前を読んで照らす歩数の頭打ち（書体ごとに 2^18。大きい版はファイルごとの 2^22 でも止まるので、書体ごとの分は小さい版で見る。同じ名前を探す照らしの分は、読む分に隠れて見えない）",
            names(size.of(60_000, 600), &|_| 1024),
        ),
        (
            "font-name-many",
            "400×200・どれも違う名前 257 個の名前の表と、ふつうの書体",
            "書体ごとの名前の数の頭打ち（256）",
            names(257, &|k| 2 * k + 2),
        ),
    ] {
        put(name, params, Expect::Skipped, look, text(), vec![font, good()]);
    }
    // 書体の数が 2^32−1 で、位置の並びがどれも同じ書体を指す TTC
    let repeated = {
        let claimed = size.of(65_536usize, 300);
        let one = collection(&[named(boxes(plain(), 4))]);
        // 1 書体の TTC の表の位置を、増えた位置の並びの分だけずらす
        let shift = u32::try_from((claimed - 1) * 4).expect("位置");
        let mut b = Be::new().bytes(b"ttcf").u16(1).u16(0).u32(u32::MAX);
        b = (0..claimed).fold(b, |b, _| b.u32(16 + shift));
        let mut b = b.bytes(&one[16..]);
        let dir = 16 + usize::try_from(shift).expect("位置");
        let tables = usize::from(u16::from_be_bytes([b.0[dir + 4], b.0[dir + 5]]));
        for k in 0..tables {
            let at = dir + 12 + 16 * k + 8;
            let old = u32::from_be_bytes(*b.0[at..].first_chunk().expect("位置"));
            b.put_u32(at, old + shift);
        }
        b.0
    };
    put(
        "font-ttc-count",
        "400×200・書体の数が 2^32−1 で、65,536 個の位置がどれも同じ書体を指す TTC",
        Expect::Skipped,
        "1 つの TTC の書体の数の頭打ち（256）",
        text(),
        vec![repeated],
    );
    let mut cut = collection(&[named(boxes(plain(), 4)), named(boxes(plain(), 4))]);
    cut[8..12].copy_from_slice(&u32::MAX.to_be_bytes());
    put(
        "font-ttc-truncated",
        "400×200・書体の数が 2^32−1 の、2 書体の TTC（並びの後ろは書体の中身を位置と読む）",
        Expect::Skipped,
        "壊れた書体だけを飛ばす",
        text(),
        vec![cut],
    );
    // 太さの違う同じ家の書体を、256 書体ずつの TTC に入れる
    let family = |faces: usize| -> Vec<Vec<u8>> {
        let faces: Vec<FontBuilder> = (0..faces)
            .map(|k| boxes(named_font(FAMILY, "Regular", u16::try_from(1 + k * 7 % 1000).expect("太さ")), 4))
            .collect();
        faces.chunks(256).map(collection).collect()
    };
    let count = size.of(1000, 20);
    let spans =
        each(count, |i| format!("<tspan font-weight=\"{}\" x=\"{}\">A漢</tspan>\n", 1 + i * 999 / count, i % 40 * 10));
    put(
        "font-same-family-4096",
        "400×200・同じ家の名前の書体 4,096 個（太さは 1〜1,000 のくり返し）と、太さの違う tspan 1,000 個（どの書体にもない字も 1 つずつ）",
        Expect::Either,
        "選ぶ手間（家の中の太さの照らし・代わりを探す書体の数）。数えた手間で見る（選びと区切りは上限の約 37%。tspan ごとに覚えを捨てれば約 58%）。探し直しは font-same-family-repeated で見る",
        page("", &[spans]),
        family(size.of(4096, 300)),
    );
    let again = each(size.of(10_000, 100), |i| {
        let (x, y) = (i % 100 * 4, 10 + i / 100 * 2);
        format!("<tspan font-weight=\"{}\" x=\"{x}\" y=\"{y}\">漢</tspan>\n", 1 + i % 10 * 100)
    });
    put(
        "font-same-family-repeated",
        "400×200・font-same-family-4096 と同じ書体と、太さ 10 通りをくり返す、どの書体にもない同じ字の tspan 1 万個",
        Expect::Draw,
        "同じ組の選びと代わりの引きは 1 度だけ（選びは上限の約 2.5%。tspan ごとに選び直せば約 570% で断る）",
        page("", &[again]),
        family(size.of(4096, 300)),
    );
    put(
        "font-faces-4097",
        "400×200・書体 4,097 個（FontLimits の既定より 1 つ多い）",
        Expect::NoSet,
        "書体の数の上限（集まりを作らずに断る）",
        text(),
        family(4097),
    );
}
