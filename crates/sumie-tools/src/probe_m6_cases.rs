//! `probe --set m6` の試しの組：M6（文字の残り）の単位 C が測った値（m6-plan.md §5 の「C」の行）を、`tests/fonts/` の書体だけで
//! 描ける形にしたもの。値を決めた測りそのもの（乱数の文・1 字ずつの一覧など）は件数が多いので、ここには端の場合だけを置く。

use crate::probe_m5::{Case, Rec, Set};

pub(crate) const M6: Set = Set {
    id: "m6",
    head: "# M6 の照らし（試しの SVG）\n\n`cargo run -p sumie-tools --release -- probe --set m6` が作って描いた結果（m6-plan.md §5 の「C」の行）。resvg は 0.48.1、\n\
           Chrome はヘッドレス（{version}）。どちらも `tests/fonts/resvg/` の書体だけで描く（Chrome には注ぎ込んで渡す。SVG は書体を\n\
           名前で指すだけ）。試しの SVG はこのリポジトリのために書いたもの（MIT OR Apache-2.0）。\n\n\
           「書体」は使った書体と字形の数（Chrome は名前の順、resvg は置いた順）、「位置」は字ごとの始めの位置（Chrome は DOM の字、resvg は\n\
           字形の原点）、「箱」は Chrome の `getBBox`（左・上・幅・高さ）。推奨は全部 Chrome のとおり（2026-12-23 に承認）。\n\n\
           記号：A・D ＝ 書体の上下の高さ（ADR-219 の B13。整数に丸めたもの）、fs ＝ 文字の大きさ、t ＝ 線の太さ、w ＝ t を四捨五入したもの\n\
           （1 以上）。どれも画面の px。縦の位置はベースラインから下が正。\n",
    questions: QUESTIONS,
    cases,
    faces: &["Amiri-Regular.ttf", "MPLUS1p-Regular.ttf", "NotoSans-Regular.ttf", "SourceSansPro-Regular.ttf"],
};

/// 番号・題・測って決めた式。
const QUESTIONS: &[(&str, &str, &str)] = &[
    (
        "C1",
        "飾りの線の位置",
        "下線の上の端 ＝ ceil(t/2)、上線の上の端 ＝ −(A ＋ floor(t))、取り消し線の中心 ＝ −A/3。線は字と\
         同じだけ動く。`tspan` の中では、箱のずれの和を画面の px で四捨五入した分だけ、字も線も動く（DOM の値は丸めない）。\
         `dominant-baseline=\"middle\"` の上線は、x の高さ ÷ 2 が整数でなければ、さらに 1 px 上。",
    ),
    (
        "C2",
        "二重・点線・破線・波の形",
        "二重は t ＋ 1 ずらした 2 本（取り消し線は floor(t ＋ 1)）。点線は w ≤ 3 なら四角（短い線は、2w までは通し、3w までは点と間を 3 等分）、4 からは丸。破線は両端が棒で終わる。波は\
         周期 2·floor(2t ＋ 1) ＋ 1。点線・破線・波は画素に寄せ、実線・二重は寄せない。",
    ),
    (
        "C3",
        "太さの端",
        "丸めて 0 以下の長さと %：実線・二重は線なし、点線・破線は通しの 1 px、波は 1 px の波。長さと % は画面の px で整数に四捨五入する。`px`・`em` に倍率は掛からず、% は画面の px での文字の大きさに対する割合。",
    ),
    (
        "C4",
        "途切れ",
        "下線と上線は、帯に当たる字形の左右 min(t, 13) までを空ける（取り消し線は途切れない）。漢字・仮名と、全角の字のほとんどは途切れない。\
         「/」「\\」「_」も途切れない。結合記号は、塊の頭の字で決まる。太さが 1 px に足りない線も途切れる。\
         基準線のずれた `tspan` では、丸めて動いたあとの字と線で、当たるかを見る。",
    ),
    (
        "C5",
        "縦書きの線の側と位置",
        "下線は `ja` なら右、`en` なら左。上線は逆。取り消し線の中心は b ＋ A/3（b ＝ −(A − D)/2 はアルファベットのベースライン）。寝かせた字だけが途切れる。",
    ),
    (
        "C6",
        "道の上の合字・間・rotate・textLength・pathLength",
        "合字は切らずに中点で置く。`dy` は `rotate` で回したあとの字に直角。飾りの線は字ごとに、回した字に沿って引く。`rotate` は `text`・`tspan` のものだけ効く。`textLength` はどの要素でも同じ。`pathLength=\"0\"` は、0 でない\
         数の `startOffset` のときだけ何も描かない。",
    ),
    (
        "C7",
        "右から左の並べ",
        "`textLength` は見た目の順の塊の間に足す。`rotate` はもとの字の順で、軸は字の左の端。`x` は字の右の端。つながる文字には\
         `letter-spacing` の間を足さない（合字は切れる）。",
    ),
    (
        "C8",
        "双方向：塊の囲み",
        "`x`・`y`・`textPath` で切った塊が 2 つ以上あれば、塊ごとに `text` の `direction` の囲み（LRI・RLI 〜 PDI）で包み、`text` 全体を 1 つの段落\
         として解く。終わりの空白が段落の向きに戻るのは、`text` の終わりだけ。CSS の囲みは塊ごとに閉じて開き直し、\
         塊の頭の字から始まる囲みは、前の塊の終わりでも一度開いて閉じる。",
    ),
    (
        "C9",
        "右から左と縦書きの箱",
        "右から左は [x − 送り, x]。縦書きの幅は A ＋ D を x を中心に置いたもの、`sideways` と `sideways-rl` は [x − D, x ＋ A]、`sideways-lr` は [x − A, x ＋ D]。`rotate` の軸は（箱の左の端, 箱の上の端 ＋ A）。",
    ),
    ("C10", "`middle` の x の高さ", "「x」の字形の上の端 ÷ 2（`OS/2` の値より字形が先）。"),
    (
        "C11",
        "線の式は `dominant-baseline` で選ぶ",
        "字の直下の要素が `central` なら、横書きでも縦書きの式（C5）と言語の決めになる：`ja`・`ko`・札なしの下線は字の上、上線は字の下。\
         縦書きに `alphabetic` を書けば、横書きの式で、言語に依らない。内側の `auto` は、字を `text` の値の位置へ、線の式を書字方向の既定へ戻す。",
    ),
];

/// 家の名前は、どれも引用符で囲む（`Mplus 1p` は、囲まないと CSS の名前にならない：数字で始まる語がある）。
const NOTO: &str = "'Noto Sans'";
const SOURCE: &str = "'Source Sans Pro'";
const AMIRI: &str = "'Amiri'";
const MPLUS: &str = "'Mplus 1p'";

fn case(q: &'static str, name: &str, label: &str, size: (u32, u32), body: String) -> Case {
    Case { q, name: name.to_string(), label: label.to_string(), body, root: "", rec: Rec::Chrome, size }
}

/// `text` 1 つ。`more` は足す属性（頭に空白を付けて渡す）。
fn text(x: &str, y: &str, size: f64, family: &str, style: &str, more: &str, inner: &str) -> String {
    format!(
        "<text x=\"{x}\" y=\"{y}\" font-family=\"{family}\" font-size=\"{size}\" style=\"{style}\"{more}>{inner}</text>\n"
    )
}

const KINDS: [(&str, &str); 3] = [("underline", "下線"), ("overline", "上線"), ("line-through", "取り消し線")];
const SHAPES: [(&str, &str); 5] =
    [("solid", "実線"), ("double", "二重"), ("dotted", "点線"), ("dashed", "破線"), ("wavy", "波")];

fn lines(out: &mut Vec<Case>) {
    for (kind, ja) in KINDS {
        let deco = format!("text-decoration:{kind}");
        let body = [(8, 13.0), (50, 20.0), (120, 34.5), (240, 55.0)]
            .map(|(x, fs)| text(&x.to_string(), "72", fs, NOTO, &deco, "", "Han"))
            .concat();
        out.push(case("C1", &format!("c1-{kind}"), &format!("{ja}（13・20・34.5・55 px）"), (360, 94), body));
    }
    let both = "text-decoration:underline overline";
    let shifted = |x: &str, on_text: &str, on_span: &str| {
        text(x, "40", 20.0, NOTO, both, on_text, &format!("<tspan{on_span}>Han</tspan>"))
    };
    let body = shifted("8", "", " baseline-shift=\"3.5\"")
        + &shifted("78", "", " baseline-shift=\"-2.6\"")
        + &shifted("148", " dominant-baseline=\"middle\"", "")
        + &shifted("218", " dominant-baseline=\"hanging\"", "")
        + &shifted("288", "", " alignment-baseline=\"middle\"");
    let label = "基準線のずれ（`baseline-shift` 3.5・−2.6、`dominant-baseline` の `middle`・`hanging`、`alignment-baseline=\"middle\"`）";
    out.push(case("C1", "c1-baseline", label, (360, 76), body));
    let line = "text-decoration:underline";
    let middle = " dominant-baseline=\"middle\"";
    let body = text("8", "40.4", 16.0, NOTO, line, middle, "Eat")
        + &text("48", "40.4", 16.0, NOTO, line, middle, "<tspan>Eat</tspan>")
        + &text("108", "40.4", 16.0, NOTO, line, "", "<tspan dy=\"-1.7\">Eat</tspan>")
        + &text("148", "40.4", 16.0, NOTO, line, "", "<tspan baseline-shift=\"1.7\">Eat</tspan>");
    let label = "字の丸め（`y` は 40.4）：`middle` の `text` の直下と `tspan` の中、`dy=\"-1.7\"` と `baseline-shift=\"1.7\"`。どちらも右の組が 1 px 上";
    out.push(case("C1", "c1-rounded", label, (190, 60), body));
    for (shape, ja) in &SHAPES[1..] {
        let mut body = String::new();
        for (i, (kind, _)) in KINDS.iter().enumerate() {
            let deco = format!("text-decoration:{kind} {shape}");
            body += &text(&(8 + 60 * i).to_string(), "32", 20.0, NOTO, &deco, "", "Hanoi");
            body += &text(&(195 + 105 * i).to_string(), "62", 40.0, NOTO, &deco, "", "Hano");
        }
        out.push(case(
            "C2",
            &format!("c2-{shape}"),
            &format!("{ja}（20・40 px の下線・上線・取り消し線）"),
            (510, 84),
            body,
        ));
        let body = [3.5, 4.5, 6.0, 9.0, 12.0, 14.0]
            .iter()
            .enumerate()
            .map(|(i, fs)| {
                text(
                    &(8 + 84 * i).to_string(),
                    "20",
                    *fs,
                    NOTO,
                    &format!("text-decoration:underline {shape}"),
                    "",
                    "Hanoi noHa",
                )
            })
            .collect();
        out.push(case("C2", &format!("c2-{shape}-small"), &format!("{ja}（3.5〜14 px）"), (510, 36), body));
    }
    let body = ["i", "c", "e", "n", "C", "iii", "iiii", "iiiiiii"]
        .iter()
        .enumerate()
        .map(|(i, s)| text(&(8 + 40 * i).to_string(), "26", 24.0, NOTO, "text-decoration:underline dashed", "", s))
        .collect();
    out.push(case("C2", "c2-dashed-short", "短い破線（線の長さは 6・11・13・14・15・18・24・43 px。棒 2 つ分の 12 px までは通し、16 px までは棒と間を縮める）", (340, 46), body));
    let body = [14.0, 18.0, 20.0, 24.0, 26.0, 30.0, 34.0, 38.0]
        .iter()
        .enumerate()
        .map(|(i, fs)| text(&(8 + 30 * i).to_string(), "36", *fs, NOTO, "text-decoration:underline dotted", "", "i"))
        .collect();
    out.push(case("C2", "c2-dotted-short", "短い点線（1 字だけの下線。14〜38 px）", (250, 56), body));
    let body = [("dotted", 8), ("dashed", 118), ("wavy", 228)]
        .map(|(shape, x)| {
            let stretch = " textLength=\"95\" lengthAdjust=\"spacingAndGlyphs\"";
            text(&x.to_string(), "30", 20.0, NOTO, &format!("text-decoration:underline {shape}"), stretch, "Hanoi")
        })
        .concat();
    let label = "`spacingAndGlyphs` で伸ばした字の点線・破線・波（線も一緒に伸びる）";
    out.push(case("C2", "c2-stretch", label, (335, 50), body));
    let body = [("solid", 8.0), ("double", 68.0), ("dotted", 128.0), ("dashed", 188.0), ("wavy", 248.0)]
        .iter()
        .map(|(shape, x)| {
            let deco = format!("text-decoration:underline {shape}");
            text(&format!("{}", x + 0.6), "24.4", 20.0, NOTO, &deco, "", "Hanoi")
        })
        .collect();
    out.push(case("C2", "c2-fraction", "頭とベースラインが整数でない（実線・二重・点線・破線・波）", (310, 46), body));

    let thick = [
        ("zero", "0"),
        ("small", "0.4px"),
        ("half", "0.5px"),
        ("negative", "-1px"),
        ("round", "1.5px"),
        ("percent", "12%"),
        ("em", "0.2em"),
    ];
    for (name, value) in thick {
        let body = SHAPES
            .iter()
            .enumerate()
            .map(|(i, (shape, _))| {
                let deco = format!("text-decoration:underline {shape};text-decoration-thickness:{value}");
                text(&(8 + 60 * i).to_string(), "26", 20.0, NOTO, &deco, "", "Hanoi")
            })
            .collect();
        let label = format!("太さ {value}（実線・二重・点線・破線・波）");
        out.push(case("C3", &format!("c3-{name}"), &label, (310, 46), body));
    }
    let body = [(NOTO, 8), (SOURCE, 98), (AMIRI, 188), (MPLUS, 278)]
        .map(|(family, x)| {
            let deco = "text-decoration:underline line-through;text-decoration-thickness:from-font";
            text(&x.to_string(), "40", 40.0, family, deco, "", "Han")
        })
        .concat();
    let label = "太さ from-font（4 つの書体の `post` の下線の太さ。取り消し線も同じ）";
    out.push(case("C3", "c3-from-font", label, (390, 60), body));
    let of = |value: &str| format!("text-decoration:underline;text-decoration-thickness:{value}");
    let body = text("8", "32", 26.0, NOTO, &of("2px"), "", "Hanoi")
        + "<g transform=\"scale(2)\">"
        + &text("60", "16", 13.0, NOTO, &of("2px"), "", "Hanoi")
        + &text("115", "16", 13.0, NOTO, &of("12%"), "", "Hanoi")
        + "</g>";
    let label =
        "太さ 2px：26 px のままと、13 px を 2 倍（どちらも画面で 2 px）。右は 2 倍の 12%（26 px の 12% で 3 px）";
    out.push(case("C3", "c3-scale", label, (330, 46), body));
    let deco = "text-decoration:underline;text-decoration-thickness:40px";
    out.push(case(
        "C3",
        "c3-large",
        "太さ 40px（下線は 20 px 下がる）",
        (120, 90),
        text("8", "24", 20.0, NOTO, deco, "", "Hanoi"),
    ));
}

fn skips(out: &mut Vec<Case>) {
    let mut one =
        |name: &str, label: &str, size: (u32, u32), body: String| out.push(case("C4", name, label, size, body));
    let row = |deco: &str, family: &str, word: &str| {
        text("8", "50", 20.0, family, deco, "", word) + &text("150", "50", 38.0, family, deco, "", word)
    };
    one("c4-under", "下線と下に出る字", (340, 70), row("text-decoration:underline", NOTO, "ag;jpQ,y"));
    one(
        "c4-over",
        "上線と、上に重なった記号",
        (340, 70),
        row("text-decoration:overline", NOTO, "aÉ\u{302}\u{301}bḱ\u{302}\u{301}o"),
    );
    one("c4-through", "取り消し線は途切れない", (340, 70), row("text-decoration:line-through", NOTO, "ag;jpQ,y"));
    for (shape, ja) in &SHAPES[1..] {
        let body = row(&format!("text-decoration:underline {shape}"), NOTO, "ag;jpQ,y");
        one(&format!("c4-{shape}"), &format!("{ja}の途切れ"), (340, 70), body);
    }
    let deco = "text-decoration:underline;text-decoration-thickness:20px";
    one("c4-limit", "太さ 20px（空けるのは 13 px まで）", (340, 80), text("8", "50", 48.0, NOTO, deco, "", "nnnjnnnn"));
    let under = "text-decoration:underline";
    let word = "https://a.jp/q_y\\j";
    let body = text("8", "24", 14.0, SOURCE, under, "", word) + &text("8", "56", 26.0, SOURCE, under, "", word);
    one("c4-url", "「/」「\\」「_」は途切れない", (340, 70), body);
    let body = [(8, 5.0), (70, 7.0), (150, 8.0), (240, 9.5)]
        .map(|(x, fs)| text(&x.to_string(), "30", fs, NOTO, under, "", "gypsy jug"))
        .concat();
    one("c4-thin", "1 px に足りない太さの線（5・7・8・9.5 px の字）", (340, 46), body);
    let stretch = " textLength=\"300\" lengthAdjust=\"spacingAndGlyphs\"";
    let body = text("8", "40", 38.0, NOTO, "text-decoration:underline", stretch, "ngnjn");
    one("c4-stretch", "横に伸ばした字（空きも伸びる）", (340, 70), body);
    one(
        "c4-cjk",
        "漢字・仮名・全角の字は途切れない（どの字も、線の高さまで下に出ている）",
        (340, 70),
        text("8", "40", 36.0, MPLUS, under, "", "永ぐギｇｊ（」，"),
    );
    let deco = "text-decoration:underline;text-decoration-thickness:8px";
    one(
        "c4-wide",
        "和文の書体でも、ラテンの字は途切れる",
        (340, 70),
        text("8", "40", 36.0, MPLUS, deco, "", "永g永j永"),
    );
    let shifted = |x: u32, shape: &str, on_text: &str, on_span: &str| {
        let inner = format!("<tspan{on_span}>gypsy</tspan>");
        text(&x.to_string(), "40", 16.0, NOTO, &format!("text-decoration:underline {shape}"), on_text, &inner)
    };
    let body = shifted(8, "dotted", " dominant-baseline=\"middle\"", "")
        + &shifted(68, "dashed", " dominant-baseline=\"middle\"", "")
        + &shifted(128, "dotted", "", " baseline-shift=\"3.6\"")
        + &shifted(188, "dashed", "", " baseline-shift=\"3.6\"")
        + &shifted(248, "dashed", "", " baseline-shift=\"-2.3\"");
    let label = "基準線のずれた `tspan` の点線・破線（`dominant-baseline=\"middle\"` の 2 つ、`baseline-shift` 3.6 の 2 つと −2.3）";
    one("c4-shifted", label, (310, 60), body);
    let deco = "text-decoration:underline";
    one(
        "c4-mark",
        "結合記号（下の点・下の線）",
        (340, 70),
        text("8", "40", 38.0, NOTO, deco, "", "a\u{323}n\u{323}b\u{331}x\u{323}\u{331}"),
    );
    one(
        "c4-mark-cjk",
        "漢字に付いた記号は途切れず、ラテンの字に付いた記号は途切れる",
        (340, 70),
        text("8", "40", 38.0, MPLUS, deco, "", "永\u{323}永\u{331}a\u{323}n\u{331}"),
    );
}

fn vertical_lines(out: &mut Vec<Case>) {
    let cases = [
        ("ja-under", "ja", "underline", "`ja` の下線（右）"),
        ("ja-over", "ja", "overline", "`ja` の上線（左）"),
        ("en-under", "en", "underline", "`en` の下線（左）"),
        ("en-over", "en", "overline", "`en` の上線（右）"),
        ("through", "ja", "line-through", "取り消し線"),
    ];
    for (name, lang, kind, label) in cases {
        let style = format!("writing-mode:vertical-rl;text-decoration:{kind}");
        let lang = format!(" xml:lang=\"{lang}\"");
        let body = text("30", "8", 20.0, MPLUS, &style, &lang, "漢字Ag")
            + &text("90", "8", 33.0, MPLUS, &style, &lang, "漢字A");
        out.push(case("C5", &format!("c5-{name}"), label, (130, 110), body));
    }
    for (shape, ja) in &SHAPES[1..] {
        let style = format!("writing-mode:vertical-rl;text-decoration:underline {shape}");
        let body = text("30", "8", 20.0, MPLUS, &style, " xml:lang=\"ja\"", "漢字Ag")
            + &text("90", "8", 33.0, MPLUS, &style, " xml:lang=\"ja\"", "漢字A")
            + &text("150.4", "8.4", 20.0, MPLUS, &style, " xml:lang=\"en\"", "漢字Ag");
        let label = format!("縦書きの{ja}（`ja` の 20・33 px と、`en` で端数の位置）");
        out.push(case("C5", &format!("c5-{shape}"), &label, (180, 110), body));
    }
    let body = ["mixed", "upright", "sideways"]
        .iter()
        .enumerate()
        .map(|(i, turn)| {
            let style = format!("writing-mode:vertical-rl;text-orientation:{turn};text-decoration:underline");
            text(&(30 + 45 * i).to_string(), "8", 26.0, NOTO, &style, " xml:lang=\"en\"", "gjQy")
        })
        .collect();
    let label = "字の向きと途切れ（`text-orientation` の `mixed`・`upright`・`sideways`。`sideways` の線は横書きの式）";
    out.push(case("C5", "c5-turned", label, (160, 160), body));
    let line = |mode: &str| format!("writing-mode:{mode};text-decoration:underline");
    let body = text("40", "8", 26.0, MPLUS, &line("sideways-rl"), "", "漢Ag")
        + &text("110", "92", 26.0, MPLUS, &line("sideways-lr"), "", "漢Ag");
    let label = "`sideways-rl` と `sideways-lr` の下線（どちらも字の下側）";
    out.push(case("C5", "c5-sideways", label, (150, 100), body));
}

fn chosen_by_baseline(out: &mut Vec<Case>) {
    let mut one = |name: &str, label: &str, size: (u32, u32), body: String| {
        out.push(case("C11", &format!("c11-{name}"), label, size, body));
    };
    let central = " dominant-baseline=\"central\"";
    for (name, lang, label) in [
        ("none", "", "横書きの `central`、札なし（下線・上線・取り消し線・波の下線）"),
        ("ja", " xml:lang=\"ja\"", "同じく `ja`"),
        ("en", " xml:lang=\"en\"", "同じく `en`"),
    ] {
        let more = format!("{central}{lang}");
        let body = ["underline", "overline", "line-through", "underline wavy"]
            .iter()
            .enumerate()
            .map(|(i, deco)| {
                let x = (10 + 85 * i).to_string();
                text(&x, "36", 24.0, NOTO, &format!("text-decoration:{deco}"), &more, "Click")
            })
            .collect();
        one(name, label, (350, 72), body);
    }
    let under = "text-decoration:underline";
    let body = text("10", "36", 24.0, NOTO, under, central, "ab<tspan dominant-baseline=\"auto\">auto</tspan>")
        + &text("140", "36", 24.0, NOTO, under, "", "ab<tspan dominant-baseline=\"central\">cent</tspan>")
        + &text("260", "36", 24.0, NOTO, under, "", "ab<tspan alignment-baseline=\"central\">al</tspan>");
    let label = "`central` の中の `auto`、`tspan` だけの `central`、`alignment-baseline=\"central\"`（式は変わらない）";
    one("nested", label, (350, 72), body);
    let auto = "<tspan dominant-baseline=\"auto\">auto</tspan>";
    let body =
        text("10", "36", 24.0, NOTO, under, "", &format!("<tspan dominant-baseline=\"middle\">mid{auto}</tspan>"))
            + &text("180", "36", 24.0, NOTO, under, " dominant-baseline=\"middle\"", &format!("mid{auto}"));
    let label =
        "`middle` の `tspan` の中の `auto`（`text` の値へ戻る）と、`middle` の `text` の中の `auto`（ずれたまま）";
    one("auto", label, (350, 72), body);
    let body = ["ja", "en"]
        .iter()
        .enumerate()
        .map(|(i, lang)| {
            let more = format!(" xml:lang=\"{lang}\" dominant-baseline=\"alphabetic\"");
            text(
                &(40 + 60 * i).to_string(),
                "8",
                24.0,
                MPLUS,
                "writing-mode:vertical-rl;text-decoration:underline",
                &more,
                "漢字Ag",
            )
        })
        .collect();
    one("vertical", "縦書きの `alphabetic`（`ja`・`en`。どちらも左）", (130, 110), body);
}

fn path(out: &mut Vec<Case>) {
    const D: &str = "M20 88A200 200 0 0 1 300 88";
    let size = (320, 100);
    let guide = format!("<path id=\"p\" d=\"{D}\" fill=\"none\" stroke=\"#ccc\"/>\n");
    let run = |style: &str, on_text: &str, on_path: &str, inner: &str| {
        format!(
            "{guide}<text font-family=\"{SOURCE}\" font-size=\"26\" style=\"{style}\"{on_text}><textPath href=\"#p\"{on_path}>{inner}</textPath></text>"
        )
    };
    let cases = [
        ("ligature", "合字（fi・ffl）", run("", "", "", "office waffle")),
        ("letter-spacing", "letter-spacing 4px（合字にしない）", run("letter-spacing:4px", "", "", "office")),
        ("word-spacing", "word-spacing 20px", run("word-spacing:20px", "", "", "of a ffl")),
        ("rotate-text", "`text` の rotate=\"30\"", run("", " rotate=\"30\"", "", "office")),
        ("dy", "`dy=\"8\"` と、`dy=\"8\"` ＋ rotate=\"45\"", {
            run("", "", "", "of<tspan dy=\"8\">fi</tspan><tspan rotate=\"45\">ce</tspan>")
        }),
        ("rotate-tspan", "`tspan` の rotate=\"0 45\"", run("", "", "", "<tspan rotate=\"0 45\">office</tspan>")),
        ("rotate-path", "`textPath` の rotate（効かない）", run("", "", " rotate=\"30\"", "office")),
        ("length-text", "`text` の textLength=\"220\"", run("", " textLength=\"220\"", "", "office")),
        ("length-path", "`textPath` の textLength=\"220\"", run("", "", " textLength=\"220\"", "office")),
        ("length-tspan", "`tspan` の textLength=\"220\"", run("", "", "", "<tspan textLength=\"220\">office</tspan>")),
        (
            "length-stretch",
            "`textLength` で字も伸ばす",
            run("", " textLength=\"220\" lengthAdjust=\"spacingAndGlyphs\"", "", "office"),
        ),
        ("length-middle", "`textLength` と text-anchor=\"middle\"", {
            run("text-anchor:middle", " textLength=\"220\"", " startOffset=\"50%\"", "office")
        }),
    ];
    for (name, label, body) in cases {
        out.push(case("C6", &format!("c6-{name}"), label, size, body));
    }
    let under = |shape: &str| format!("letter-spacing:4px;text-decoration:underline {shape}");
    for (shape, ja) in [("solid", "実線"), ("dotted", "点線")] {
        let label = format!("道の上の下線（{ja}。字ごとに引き直す）");
        out.push(case("C6", &format!("c6-under-{shape}"), &label, size, run(&under(shape), "", "", "office")));
    }
    let body = text("20", "40", 26.0, SOURCE, &under("solid"), " rotate=\"20\"", "office")
        + &text("170", "40", 26.0, SOURCE, &under("dotted"), " rotate=\"20\"", "office");
    out.push(case("C6", "c6-under-turned", "`rotate` の字の下線（実線・点線。字ごとに引き直す）", size, body));
    let after = |style: &str, on_text: &str, inner: &str, next: &str| {
        format!(
            "{guide}<text font-family=\"{SOURCE}\" font-size=\"26\" style=\"{style}\"{on_text}><textPath href=\"#p\">{inner}</textPath>{next}</text>"
        )
    };
    let next = "<tspan y=\"94\">y</tspan>";
    let label = "道のあとの字に `y` だけ：x は、中の `x=\"90\"` も入れて並べた終わりの位置";
    out.push(case("C6", "c6-after-y", label, size, after("", "", "ab<tspan x=\"90\">cd</tspan>", next)));
    let next = "<tspan x=\"150\">x</tspan>";
    let label = "道のあとの字に `x` だけ：y は中身の `dy` の和（40）";
    out.push(case("C6", "c6-after-x", label, size, after("", "", "o<tspan dy=\"40\">f</tspan>", next)));
    let lengths = [
        ("none", "", "startOffset なし"),
        ("zero", " startOffset=\"0\"", "startOffset=\"0\""),
        ("percent", " startOffset=\"25%\"", "startOffset=\"25%\""),
        ("number", " startOffset=\"5\"", "startOffset=\"5\"（何も描かない）"),
    ];
    for (name, offset, label) in lengths {
        let body = format!(
            "<path id=\"p\" d=\"{D}\" pathLength=\"0\" fill=\"none\" stroke=\"#ccc\"/>\n\
             <text font-family=\"{SOURCE}\" font-size=\"26\"><textPath href=\"#p\"{offset}>office</textPath></text>"
        );
        out.push(case("C6", &format!("c6-zero-{name}"), &format!("pathLength=\"0\" と {label}"), size, body));
    }
    let body = format!(
        "<path id=\"p\" d=\"{D}\" pathLength=\"-3\" fill=\"none\" stroke=\"#ccc\"/>\n\
         <text font-family=\"{SOURCE}\" font-size=\"26\"><textPath href=\"#p\" startOffset=\"50\">office</textPath></text>"
    );
    out.push(case("C6", "c6-negative", "pathLength=\"-3\"（読まない）と startOffset=\"50\"", size, body));
}

fn right_to_left(out: &mut Vec<Case>) {
    let mut one = |name: &str, label: &str, x: &str, style: &str, more: &str, inner: &str| {
        let style = if style.is_empty() { "direction:rtl".to_string() } else { format!("direction:rtl;{style}") };
        out.push(case("C7", &format!("c7-{name}"), label, (340, 60), text(x, "36", 28.0, AMIRI, &style, more, inner)));
    };
    one("plain", "そのまま", "320", "", "", "سلام لا abc");
    one("length", "textLength=\"280\"", "320", "", " textLength=\"280\"", "سلام لا abc");
    one("shrink", "textLength=\"80\"", "320", "", " textLength=\"80\"", "سلام لا abc");
    one("stretch", "字も伸ばす", "320", "", " textLength=\"280\" lengthAdjust=\"spacingAndGlyphs\"", "سلام لا abc");
    one("rotate", "rotate=\"0 20 40 0 30\"", "320", "", " rotate=\"0 20 40 0 30\"", "سلام لا");
    one("x", "x の並び", "320 270 220", "", "", "سلام لا");
    one("dx", "dx の並び", "320", "", " dx=\"0 -10 5\"", "سلام لا");
    one("letter-spacing", "letter-spacing 6px（ラテンの字だけに効く）", "320", "letter-spacing:6px", "", "سلام abc");
    let style = "direction:rtl;letter-spacing:6px;text-decoration:underline";
    let body = text("150", "36", 28.0, MPLUS, style, "", "אבגד");
    let label = "ヘブライ文字の letter-spacing 6px（間は字の右側。初めの字は、始点から間の分だけ左へ離れる）";
    let hebrew = case("C7", "c7-letter-spacing-hebrew", label, (170, 60), body);
    one("middle", "text-anchor=\"middle\"", "170", "text-anchor:middle", "", "سلام abc");
    out.push(hebrew);
}

fn bidi(out: &mut Vec<Case>) {
    let mut one = |name: &str, label: &str, more: &str, inner: &str| {
        let more = format!(" xml:space=\"preserve\"{more}");
        out.push(case("C8", &format!("c8-{name}"), label, (400, 84), text("170", "30", 24.0, AMIRI, "", &more, inner)));
    };
    let rtl = " direction=\"rtl\"";
    one("one", "塊 1 つ（左から右の文の約物）", "", "سلام!");
    one("lines", "tspan で改行した右から左の文", rtl, "سلام 12!<tspan x=\"170\" y=\"64\">سلام ab.</tspan>");
    one("lines-ltr", "同じ文で direction は左から右", "", "سلام 12!<tspan x=\"170\" y=\"64\">سلام ab.</tspan>");
    one("dx", "`dx` では切れない", "", "سلا<tspan dx=\"6\">م ab!</tspan>");
    one("tail", "終わりの空白（右から左）", rtl, "ab  <tspan x=\"170\" y=\"64\">ab  </tspan>");
    one("path", "textPath の前で切れる", "", "سلام!<textPath path=\"M20 64H380\">سلام 12!</textPath>ab");
    one("isolate", "CSS の囲みは塊ごとに閉じて、次の塊で開き直す", "", {
        "ab<tspan direction=\"rtl\" style=\"unicode-bidi:isolate\">12 cd<tspan x=\"170\" y=\"64\">34 ef!</tspan></tspan>"
    });
    one("override", "字で書いた U+202E は塊の先へ続かない", "", "ab&#x202e;cd<tspan x=\"170\" y=\"64\">efg</tspan>");
    one("close", "字で書いた U+2069 は塊の囲みを先に閉じる", "", "ab<tspan x=\"170\" y=\"64\">س&#x2069;لام!</tspan>");
    let span = "direction=\"rtl\" style=\"unicode-bidi:embed\"";
    let inner = format!("<tspan {span}>سلام  </tspan><tspan {span} x=\"170\" y=\"64\">سلام  </tspan>");
    one(
        "tail-embed",
        "左から右の文の中の右から左の埋め込み：1 行目の終わりの空白は字の左、`text` の終わりの空白は右",
        "",
        &inner,
    );
    let inner = "c אב <tspan x=\"170\" y=\"64\" style=\"direction:rtl;unicode-bidi:bidi-override\">\
                 <tspan style=\"unicode-bidi:isolate\">אב</tspan>b</tspan>";
    let label = "塊の頭で始まる入れ子の囲み：前の塊の終わりでも一度開くので、1 行目の終わりの空白はヘブライ文字の左";
    let more = " xml:space=\"preserve\"";
    out.push(case("C8", "c8-reopen", label, (400, 84), text("170", "30", 24.0, MPLUS, "", more, inner)));
    let plain = "unicode-bidi:plaintext";
    let space = " xml:space=\"preserve\"";
    let body = text("170", "30", 24.0, AMIRI, plain, space, "سلام  ")
        + &text("20", "64", 24.0, AMIRI, plain, space, "ab  <tspan x=\"170\">سلام  </tspan>");
    out.push(case("C8", "c8-plaintext", "`plaintext`：塊 1 つ（終わりの空白は左）と、塊 2 つ", (400, 84), body));
}

fn boxes(out: &mut Vec<Case>) {
    let mut one = |name: &str, label: &str, family: &str, style: &str, more: &str, inner: &str| {
        let body = text("60", "10", 28.0, family, style, more, inner);
        out.push(case("C9", &format!("c9-{name}"), label, (120, 140), body));
    };
    one("vertical", "縦書き（漢字とラテンの字）", MPLUS, "writing-mode:vertical-rl", "", "漢字Ag");
    one(
        "other-face",
        "代わりの書体の字（高さは名前で選んだ書体のもの）",
        "'Noto Sans','Mplus 1p'",
        "writing-mode:vertical-rl",
        "",
        "漢A",
    );
    one("spacing", "縦書きの letter-spacing", MPLUS, "writing-mode:vertical-rl;letter-spacing:6px", "", "漢字A");
    one("length", "縦書きの textLength", MPLUS, "writing-mode:vertical-rl", " textLength=\"120\"", "漢字A");
    one("rotate", "縦書きの rotate=\"30\"", MPLUS, "writing-mode:vertical-rl", " rotate=\"30\"", "漢A");
    one("dx", "縦書きの dx", MPLUS, "writing-mode:vertical-rl", " dx=\"0 8\"", "漢字");
    one(
        "sideways",
        "text-orientation: sideways",
        MPLUS,
        "writing-mode:vertical-rl;text-orientation:sideways",
        "",
        "漢Ag",
    );
    one(
        "sideways-rotate",
        "text-orientation: sideways の rotate=\"30\"（軸は x − D。立てた字の x − H/2 より右）",
        MPLUS,
        "writing-mode:vertical-rl;text-orientation:sideways",
        " rotate=\"30\"",
        "漢A",
    );
    one("sideways-rl", "writing-mode: sideways-rl", MPLUS, "writing-mode:sideways-rl", "", "漢Ag");
    let body = text("60", "130", 28.0, MPLUS, "writing-mode:sideways-lr", "", "漢Ag");
    let sideways = case("C9", "c9-sideways-lr", "writing-mode: sideways-lr（下から上へ進む）", (120, 140), body);
    one("upright", "text-orientation: upright", MPLUS, "writing-mode:vertical-rl;text-orientation:upright", "", "漢Ag");
    out.push(sideways);
    let body = text("60", "130", 28.0, AMIRI, "writing-mode:vertical-rl;direction:rtl", "", "سلام");
    out.push(case("C9", "c9-rtl-vertical", "縦書きの右から左（下から上へ進む）", (120, 140), body));
    let body = text("150", "40", 28.0, AMIRI, "direction:rtl", "", "سلام");
    out.push(case("C9", "c9-rtl", "横書きの右から左", (170, 60), body));
}

fn middle(out: &mut Vec<Case>) {
    let body = [(NOTO, 8), (SOURCE, 88), (AMIRI, 168), (MPLUS, 248)]
        .map(|(family, x)| text(&x.to_string(), "30", 30.0, family, "", " dominant-baseline=\"middle\"", "xHg"))
        .concat();
    let guide = "<path d=\"M0 30H330\" stroke=\"#f99\"/>\n";
    out.push(case("C10", "c10-middle", "4 つの書体の middle（横の線が y ＝ 30）", (330, 60), format!("{guide}{body}")));
    let guide = "<path d=\"M0 120H180\" stroke=\"#f99\"/>\n";
    let body = text("10", "120", 300.0, AMIRI, "", " dominant-baseline=\"middle\"", "x");
    let label = "大きい `x`（300 px の Amiri。`OS/2` の `sxHeight` を使うと、字が 1 px 下がる）";
    out.push(case("C10", "c10-glyph-first", label, (180, 200), format!("{guide}{body}")));
}

pub(crate) fn cases() -> Vec<Case> {
    let mut out = Vec::new();
    lines(&mut out);
    skips(&mut out);
    vertical_lines(&mut out);
    chosen_by_baseline(&mut out);
    path(&mut out);
    right_to_left(&mut out);
    bidi(&mut out);
    boxes(&mut out);
    middle(&mut out);
    for c in &mut out {
        c.body = c.body.replace(" style=\"\"", "");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::probe_m5::document;

    #[test]
    fn names_are_unique_and_every_question_has_cases() {
        let all = cases();
        let mut names: Vec<&str> = all.iter().map(|c| c.name.as_str()).collect();
        names.sort_unstable();
        let n = names.len();
        names.dedup();
        assert_eq!(names.len(), n);
        for (q, ..) in QUESTIONS {
            assert!(all.iter().any(|c| c.q == *q), "{q}");
        }
        assert!(all.iter().all(|c| QUESTIONS.iter().any(|q| q.0 == c.q)));
    }

    /// 置いてある SVG が、ここの形から書くものと全文で同じで、表の頭・問い・試しの行も今のもの（変えたのに流し直していない、を見つける）。
    /// 表の測った列（書体・位置・箱）は、Chrome が要るので見ない。
    #[test]
    fn the_files_in_the_repository_are_these_cases() {
        let dir = crate::corpus::workspace_root().join("tests/svg/m6-probe");
        let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap_or_default();
        let readme = read("README.md");
        let mut parts: Vec<String> = M6.head.split("{version}").map(String::from).collect();
        assert_eq!(parts.len(), 2);
        parts.extend(QUESTIONS.iter().map(|(q, title, note)| format!("\n## {q} {title}\n\n{note}\n\n| 試し |")));
        let mut want = Vec::new();
        for c in cases() {
            let name = format!("{}.svg", c.name);
            assert_eq!(read(&name), document(&c.body, c.root, c.size), "{name}：probe --set m6 を流し直す");
            parts.push(format!("\n| `{}` | {} | ", c.name, c.label.replace('|', "\\|")));
            want.push(name);
        }
        for p in &parts {
            assert!(readme.contains(p.as_str()), "README.md に「{p}」がない：probe --set m6 を流し直す");
        }
        assert_eq!(readme.lines().filter(|l| l.starts_with("| `")).count(), want.len());
        let mut have: Vec<String> = std::fs::read_dir(&dir)
            .map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
            .unwrap_or_default();
        have.retain(|n| n.ends_with(".svg"));
        have.sort_unstable();
        want.sort_unstable();
        assert_eq!(have, want);
    }
}
