//! `probe --set m5` の試しの組（問いごと）。何を見るかと推奨は、共有メモの問いの文書（`m5-b1-questions.md`）と同じ番号。

use crate::probe_m5::{Case, Rec};

/// 問いの番号・題・絵の説明。
pub(crate) const QUESTIONS: &[(&str, &str, &str)] = &[
    ("B1", "可変フォントの太さと幅", "1 つの書体の中で太さを動かせる書体。システムの書体のまま選んだとき"),
    ("B2", "大きさで形が変わる書体（macOS の system-ui ＝ SF）", "下の 2 行は、紙の上では同じ 30 px"),
    ("B5", "書体名の当て方", "当たらなければ、並びの次の書体（この絵では Papyrus）になる"),
    ("B6", "漢字の代わりの書体を、言語の指定で替えるか", "Arial を指定した文の漢字。推奨の列は「替えない」"),
    ("B7", "異体字・絵文字・私用の字", "推奨の列の四角は「書体に字がない」の印。カラーの絵文字は v1 の外"),
    ("B8", "空白の扱い", ""),
    ("B9", "字ごとの位置の指定と、合字・結合文字・そろえ", ""),
    ("B10", "字の間・語の間", ""),
    ("B16", "書体の機能の指定（カーニング・合字・数字・小型の大文字など）と、約物の詰め", ""),
    ("B20", "言語の指定で字の形を替えるか（書体が持つ切り替え）", ""),
    ("B21", "記号の付いた字（結合文字）を、どの書体で描くか", ""),
];

const W: u32 = 330;

/// `style` は `font-family` から。文字は 26 px、行の高さは 46。
fn line(q: &'static str, name: &str, label: &str, style: &str, text: &str, rec: Rec) -> Case {
    let body = format!("<text x=\"8\" y=\"32\" font-size=\"26\" style=\"{style}\">{text}</text>");
    raw(q, name, label, body, rec)
}

fn raw(q: &'static str, name: &str, label: &str, body: String, rec: Rec) -> Case {
    Case { q, name: name.to_string(), label: label.to_string(), body, root: "", rec, size: (W, 46) }
}

/// 推奨の列だけ中身を替える。
fn instead(style: &str, text: &str) -> Rec {
    Rec::Body(format!("<text x=\"8\" y=\"32\" font-size=\"26\" style=\"{style}\">{text}</text>"))
}

fn b1(out: &mut Vec<Case>) {
    let word = "Hamburgefonstiv 123";
    for w in [400, 450, 500, 550, 600] {
        let style = format!("font-family:'STIX Two Text';font-weight:{w}");
        let (note, rec) = if w % 100 == 50 {
            // 連続に動かした絵は、軸の値をじかに渡して作る（resvg は 100 刻みでない太さを読まず、400 で描く）
            let axis = format!("font-family:'STIX Two Text';font-variation-settings:'wght' {w}");
            ("（Chrome は 1 つ上の段と同じ絵）", instead(&axis, word))
        } else {
            ("", Rec::Chrome)
        };
        out.push(line("B1", &format!("b1-stix-{w}"), &format!("STIX Two Text・太さ {w}{note}"), &style, word, rec));
    }
    for w in [300, 400, 700, 900] {
        let style = format!("font-family:Skia;font-weight:{w}");
        out.push(line("B1", &format!("b1-skia-{w}"), &format!("Skia・太さ {w}"), &style, word, Rec::Chrome));
    }
    let style = "font-family:Skia;font-stretch:condensed";
    out.push(line("B1", "b1-skia-condensed", "Skia・幅を狭く", style, word, Rec::Chrome));
}

fn b2(out: &mut Vec<Case>) {
    for s in [12, 20, 28] {
        let body = format!(
            "<text x=\"8\" y=\"32\" style=\"font-family:system-ui;font-size:{s}px\">Hamburgefonstiv AVA</text>"
        );
        out.push(raw("B2", &format!("b2-size-{s}"), &format!("system-ui・{s} px"), body, Rec::Chrome));
    }
    // 紙の上の大きさがぴったり同じだと、Chrome は先に作った方の書体を使い回す。わずかにずらす
    for (name, label, size, scale) in
        [("b2-30", "30 px をそのまま", 30.0, 1), ("b2-15x2", "15 px を 2 倍に拡大", 15.01, 2)]
    {
        let body = format!(
            "<g transform=\"translate(8 32) scale({scale})\"><text style=\"font-family:system-ui;font-size:{size}px\">Hamburgefonstiv AVA</text></g>"
        );
        out.push(raw("B2", name, label, body, Rec::Chrome));
    }
}

fn b5(out: &mut Vec<Case>) {
    let word = "Aa Rg Hamburg 123";
    let rows = [
        ("hoefler", "Hoefler Text（飾りだけの書体が同じ名前）", "'Hoefler Text'", "", Rec::Chrome),
        ("ps-light", "HelveticaNeue-Light（PostScript の名前）", "'HelveticaNeue-Light'", "", Rec::Chrome),
        ("ps-bold", "Arial-BoldMT（同）", "'Arial-BoldMT'", "", Rec::Chrome),
        ("ps-light-700", "HelveticaNeue-Light に太さ 700", "'HelveticaNeue-Light'", ";font-weight:700", Rec::Chrome),
        ("group", "Avenir Next Medium（太さまで入った家の名前）", "'Avenir Next Medium'", "", Rec::Chrome),
        ("ja", "ヒラギノ角ゴ ProN（日本語の名前）", "'ヒラギノ角ゴ ProN'", "", Rec::Chrome),
        ("full", "Helvetica Neue Light（全体の名前）", "'Helvetica Neue Light'", "", Rec::Chrome),
        ("dot", ".SF NS（点で始まる名前）", "'.SF NS'", "", Rec::Resvg),
    ];
    for (name, label, family, more, rec) in rows {
        let style = format!("font-family:{family},Papyrus{more}");
        out.push(line("B5", &format!("b5-{name}"), label, &style, word, rec));
    }
}

fn b6(out: &mut Vec<Case>) {
    let body = |lang: &str| {
        format!("<text x=\"8\" y=\"32\" font-size=\"26\" style=\"font-family:Arial\"{lang}>直骨角令海 Aa</text>")
    };
    for (name, label) in [
        ("", "言語の指定なし"),
        ("ja", "日本語"),
        ("zh-CN", "中国語（簡体）"),
        ("zh-TW", "中国語（繁体）"),
        ("ko", "韓国語"),
    ] {
        let lang = if name.is_empty() { String::new() } else { format!(" xml:lang=\"{name}\"") };
        let file = format!("b6-{}", if name.is_empty() { "none" } else { name });
        let label = if name.is_empty() { label.to_string() } else { format!("xml:lang=\"{name}\"：{label}") };
        out.push(raw("B6", &file, &label, body(&lang), Rec::Body(body(""))));
    }
}

fn b7(out: &mut Vec<Case>) {
    let arial = "font-family:Arial";
    // U+F0000 は Arial にない字なので、Chrome は Arial の四角を描く
    let boxed = "&#xF0000;";
    let ping = "font-family:'PingFang SC'";
    out.push(line(
        "B7",
        "b7-ivs",
        "異体字の指定つき（葛・辻）。指定した書体に異体字がない",
        ping,
        "葛&#xE0100;葛 辻&#xE0100;辻",
        Rec::Chrome,
    ));
    out.push(line("B7", "b7-heart", "❤（指定なし）", arial, "A&#x2764;B", Rec::Chrome));
    out.push(line(
        "B7",
        "b7-heart-emoji",
        "❤ ＋「絵文字で」の指定",
        arial,
        "A&#x2764;&#xFE0F;B",
        instead(arial, "A&#x2764;B"),
    ));
    out.push(line(
        "B7",
        "b7-smile",
        "😀（絵文字にしかない字）",
        arial,
        "A&#x1F600;B",
        instead(arial, &format!("A{boxed}B")),
    ));
    let family = "A&#x1F468;&#x200D;&#x1F469;&#x200D;&#x1F467;B";
    out.push(line(
        "B7",
        "b7-family",
        "家族の絵文字（3 つをつないだもの）",
        arial,
        family,
        instead(arial, &format!("A{boxed}{boxed}{boxed}B")),
    ));
    out.push(line("B7", "b7-private", "私用の字 U+E000", arial, "A&#xE000;B", Rec::Chrome));
    out.push(line("B7", "b7-apple", "Apple のロゴ U+F8FF", arial, "A&#xF8FF;B", Rec::Chrome));
}

fn b8(out: &mut Vec<Case>) {
    let a = "font-family:Arial";
    out.push(line(
        "B8",
        "b8-pre",
        "CSS の white-space: pre（空白 3 つ）",
        &format!("{a};white-space:pre"),
        "A   B",
        Rec::Chrome,
    ));
    out.push(line("B8", "b8-tspan", "A<tspan> B </tspan> C", a, "A<tspan> B </tspan> C", Rec::Chrome));
    let preserve = |css: &str| {
        format!("<text x=\"8\" y=\"32\" font-size=\"26\" style=\"{a}{css}\" xml:space=\"preserve\">A   B</text>")
    };
    out.push(raw("B8", "b8-preserve", "xml:space=\"preserve\"（空白 3 つ）", preserve(""), Rec::Chrome));
    let label = "xml:space=\"preserve\" と white-space: normal の両方";
    out.push(raw("B8", "b8-both", label, preserve(";white-space:normal"), Rec::Chrome));
    out.push(line("B8", "b8-line-separator", "行の区切りの字 U+2028", a, "A&#x2028;B C", Rec::Chrome));
}

fn b9(out: &mut Vec<Case>) {
    let (a, n) = ("font-family:Arial", "font-family:'Helvetica Neue'");
    let at = |attrs: &str, style: &str, text: &str| {
        format!("<text {attrs} font-size=\"26\" style=\"{style}\">{text}</text>")
    };
    let mut row = |name: &str, label: &str, body: String| out.push(raw("B9", name, label, body, Rec::Chrome));
    row("b9-mark-x", "q̈ab に x=\"8 40 72 104\"（記号の分は 40）", at("x=\"8 40 72 104\" y=\"32\"", a, "q&#x308;ab"));
    row("b9-mark-dy", "q̈ab に dy=\"0 -10 10\"", at("x=\"8\" y=\"32\" dy=\"0 -10 10\"", a, "q&#x308;ab"));
    row(
        "b9-mark-tspan",
        "q̈ab の記号だけを tspan に入れて x=\"60\"",
        at("x=\"8\" y=\"32\"", a, "q<tspan x=\"60\">&#x308;</tspan>ab"),
    );
    row(
        "b9-dakuten-x",
        "あ゙がx に x=\"8 40 72 104 136\"（濁点は別の字）",
        at("x=\"8 40 72 104 136\" y=\"32\"", "font-family:'Hiragino Sans'", "あ&#x3099;か&#x3099;x"),
    );
    row("b9-ligature-dx", "合字 ffi の途中に dx=\"0 0 6\"", at("x=\"8\" y=\"32\" dx=\"0 0 6\"", n, "office"));
    row(
        "b9-anchor-dx",
        "中央そろえ（赤線）で、途中に dx=\"60\"",
        guide(&at("x=\"165\" y=\"32\" text-anchor=\"middle\"", a, "AAA<tspan dx=\"60\">BBB</tspan>")),
    );
    row(
        "b9-anchor-y",
        "中央そろえで、途中の tspan に y だけ",
        guide(&at("x=\"165\" y=\"24\" text-anchor=\"middle\"", a, "AAA<tspan y=\"42\">BBB</tspan>")),
    );
}

/// そろえの基準の線（x = 165）。
fn guide(body: &str) -> String {
    format!("<path d=\"M165 0v46\" stroke=\"#f00\" stroke-width=\".5\"/>{body}")
}

fn b10(out: &mut Vec<Case>) {
    let (a, n) = ("font-family:Arial", "font-family:'Helvetica Neue'");
    let mut row = |name: &str, label: &str, body: String| out.push(raw("B10", name, label, body, Rec::Chrome));
    let text =
        |style: String, text: &str| format!("<text x=\"8\" y=\"32\" font-size=\"26\" style=\"{style}\">{text}</text>");
    row("b10-ligature-0", "合字 ffi・字の間なし", text(n.into(), "office"));
    row("b10-ligature", "合字 ffi・letter-spacing: 3px", text(format!("{n};letter-spacing:3px"), "office"));
    row("b10-percent", "letter-spacing: 10%", text(format!("{a};letter-spacing:10%"), "ABCDE"));
    row("b10-word-percent", "word-spacing: 50%", text(format!("{a};word-spacing:50%"), "A B C"));
    row(
        "b10-invisible",
        "見えない字（幅 0 の空白）の前後・letter-spacing: 10px",
        text(format!("{a};letter-spacing:10px"), "AB&#x200B;CD"),
    );
    let end = format!(
        "<text x=\"165\" y=\"32\" font-size=\"26\" text-anchor=\"middle\" style=\"{a};letter-spacing:30px\">ABC</text>"
    );
    row("b10-anchor", "中央そろえ（赤線）・letter-spacing: 30px", guide(&end));
    row(
        "b10-negative",
        "letter-spacing: -30px（字の幅より大きい負）",
        format!("<text x=\"165\" y=\"32\" font-size=\"26\" style=\"{a};letter-spacing:-30px\">ABCD</text>"),
    );
}

fn b16(out: &mut Vec<Case>) {
    let (a, n, h, s) = (
        "font-family:Arial",
        "font-family:'Helvetica Neue'",
        "font-family:'Hiragino Sans'",
        "font-family:'STIX Two Text'",
    );
    let mut row = |name: &str, label: &str, style: String, text: &str, rec: Rec| {
        out.push(line("B16", name, label, &style, text, rec))
    };
    let marks = "図」（表）、「あ」。（";
    row("b16-trim", "約物の並び（指定なし）", h.into(), marks, Rec::Chrome);
    row(
        "b16-trim-off",
        "同・text-spacing-trim: space-all",
        format!("{h};text-spacing-trim:space-all"),
        marks,
        Rec::Chrome,
    );
    row(
        "b16-palt",
        "font-feature-settings: 'palt'（和文を詰める）",
        format!("{h};font-feature-settings:'palt'"),
        "「図、表」（カナ）",
        Rec::Chrome,
    );
    row(
        "b16-oldstyle",
        "font-variant-numeric: oldstyle-nums",
        format!("{s};font-variant-numeric:oldstyle-nums"),
        "0123456789",
        Rec::Chrome,
    );
    row(
        "b16-fraction",
        "font-variant-numeric: diagonal-fractions",
        format!("{s};font-variant-numeric:diagonal-fractions"),
        "1/2 34/56",
        Rec::Chrome,
    );
    row(
        "b16-small-caps",
        "font-variant: small-caps（書体にない）",
        format!("{a};font-variant:small-caps"),
        "Small Caps 12",
        Rec::Chrome,
    );
    row(
        "b16-all-small-caps",
        "font-variant-caps: all-small-caps",
        format!("{a};font-variant-caps:all-small-caps"),
        "Small Caps 12",
        Rec::Chrome,
    );
    row("b16-size-adjust", "font-size-adjust: 0.6", format!("{a};font-size-adjust:0.6"), "Aa Rg xx", Rec::Chrome);
    row(
        "b16-speed",
        "text-rendering: optimizeSpeed（合字）",
        format!("{n};text-rendering:optimizeSpeed"),
        "office",
        Rec::Chrome,
    );
    row(
        "b16-autospace",
        "text-autospace: normal（和欧の間）",
        format!("{h};text-autospace:normal"),
        "漢字abc漢字",
        instead(h, "漢字abc漢字"),
    );
}

fn b20(out: &mut Vec<Case>) {
    let mut row = |name: &str, label: &str, style: &str, lang: &str, text: &str| {
        let lang = if lang.is_empty() { String::new() } else { format!(" xml:lang=\"{lang}\"") };
        let body = format!("<text x=\"8\" y=\"32\" font-size=\"26\" style=\"{style}\"{lang}>{text}</text>");
        out.push(raw("B20", name, label, body, Rec::Chrome));
    };
    let stix = "font-family:'STIX Two Text';font-style:italic";
    row("b20-cyrillic", "キリル文字の斜体・指定なし", stix, "", "бгдпт");
    row("b20-serbian", "同・セルビア語（sr）", stix, "sr", "бгдпт");
    row("b20-latin", "şţ・指定なし（Georgia）", "font-family:Georgia", "", "şţ ŞŢ");
    row("b20-romanian", "同・ルーマニア語（ro）", "font-family:Georgia", "ro", "şţ ŞŢ");
    row("b20-han", "漢字・指定なし（Arial Unicode MS）", "font-family:'Arial Unicode MS'", "", "直骨角令海");
    row("b20-chinese", "同・中国語（zh-CN）", "font-family:'Arial Unicode MS'", "zh-CN", "直骨角令海");
    let caps = "font-family:Arial;font-variant:small-caps";
    row("b20-turkish", "小型の大文字・トルコ語（tr）", caps, "tr", "ISTANBUL istanbul");
}

fn b21(out: &mut Vec<Case>) {
    let a = "font-family:Arial";
    out.push(line("B21", "b21-circle", "Arial の A⃝B（囲みの丸は Arial にない）", a, "A&#x20DD;B", Rec::Chrome));
    out.push(line(
        "B21",
        "b21-below",
        "Apple Chancery の x̣́ẹ（下の点が書体にない）",
        "font-family:'Apple Chancery'",
        "ax&#x301;&#x323;b e&#x323;c",
        Rec::Chrome,
    ));
    let vector = "<tspan style=\"font-family:'Arial Unicode MS'\">a&#x20D7;</tspan>b";
    out.push(line(
        "B21",
        "b21-vector",
        "Arial の a ＋ 上の矢印（矢印は Arial にない）",
        a,
        "a&#x20D7;b",
        instead(a, vector),
    ));
    out.push(line(
        "B21",
        "b21-same",
        "書体が持つ記号（Helvetica の q̈x́）",
        "font-family:Helvetica",
        "q&#x308;x&#x301;",
        Rec::Chrome,
    ));
}

pub(crate) fn cases() -> Vec<Case> {
    let mut out = Vec::new();
    for add in [b1, b2, b5, b6, b7, b8, b9, b10, b16, b20, b21] {
        add(&mut out);
    }
    out
}
