//! `probe --set m5` の試しの組（問いごと）。何を見るかと推奨は、共有メモの問いの文書（`m5-b1-questions.md`・`m5-b2-questions.md`）と
//! 同じ番号。

use crate::probe_m5::{Case, Rec};

/// 問いの番号・題・絵の説明。
pub(crate) const QUESTIONS: &[(&str, &str, &str)] = &[
    ("B1", "可変フォントの太さと幅", "1 つの書体の中で太さを動かせる書体。システムの書体のまま選んだとき"),
    ("B2", "大きさで形が変わる書体（macOS の system-ui ＝ SF）", "下の 2 行は、紙の上では同じ 30 px"),
    ("B3", "太字・斜体の合成（書体に太字や斜体がないとき）", ""),
    ("B5", "書体名の当て方", "当たらなければ、並びの次の書体（この絵では Papyrus）になる"),
    ("B6", "漢字の代わりの書体を、言語の指定で替えるか", "Arial を指定した文の漢字。推奨の列は「替えない」"),
    ("B7", "異体字・絵文字・私用の字", "推奨の列の四角は「書体に字がない」の印。カラーの絵文字は v1 の外"),
    ("B8", "空白の扱い", ""),
    ("B9", "字ごとの位置の指定と、合字・結合文字・そろえ", ""),
    ("B10", "字の間・語の間", ""),
    ("B11", "文の長さの指定（textLength・lengthAdjust）", ""),
    ("B13", "文字の外接矩形（グラデーション・filter の範囲の基準）", ""),
    ("B14", "重なる半透明の字", ""),
    ("B15", "text-rendering: optimizeSpeed", ""),
    ("B16", "書体の機能の指定（カーニング・合字・数字・小型の大文字など）と、約物の詰め", ""),
    ("B17", "負の文字の大きさと、とても大きい文字の大きさ", ""),
    ("B18", "中身のない文字に付けた filter", "赤は filter が塗った範囲"),
    ("B19", "文字の中の要素（tref・tspan の効果）", ""),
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

/// 高さのある行。
fn tall(q: &'static str, name: &str, label: &str, body: String, rec: Rec, h: u32) -> Case {
    Case { size: (W, h), ..raw(q, name, label, body, rec) }
}

fn b3(out: &mut Vec<Case>) {
    let maru = "font-family:'Hiragino Maru Gothic ProN'";
    for (name, label, extra) in [
        ("b3-regular", "丸ゴシック（この Mac には 1 つの太さしかない）", ""),
        ("b3-bold", "同じ書体に太字を指定", ";font-weight:700"),
        ("b3-italic", "同じ書体に斜体を指定", ";font-style:italic"),
        ("b3-both", "太字と斜体の両方", ";font-weight:700;font-style:italic"),
    ] {
        out.push(line("B3", name, label, &format!("{maru}{extra}"), "丸ゴシック Maru 123", Rec::Chrome));
    }
    let body = format!(
        "<text x=\"8\" y=\"62\" font-size=\"60\" style=\"{maru};font-weight:700\" fill=\"none\" stroke=\"#000\">太字 Ma</text>"
    );
    out.push(tall("B3", "b3-stroke", "太字を合成した字を、線だけで描く（線の幅 1）", body, Rec::Chrome, 80));
}

fn b11(out: &mut Vec<Case>) {
    let text = |attrs: &str, inner: &str| {
        format!("<text x=\"8\" y=\"32\" font-size=\"26\" style=\"font-family:Arial\" {attrs}>{inner}</text>")
    };
    let all = "lengthAdjust=\"spacingAndGlyphs\"";
    for (name, label, attrs, inner) in [
        ("b11-spacing", "幅 200（字の間を広げる）", "textLength=\"200\"".to_string(), "Text length"),
        ("b11-glyphs", "幅 200（字も伸ばす）", format!("textLength=\"200\" {all}"), "Text length"),
        ("b11-zero", "幅 0", "textLength=\"0\"".into(), "Text length"),
        ("b11-letter", "幅 200 と、字の間 5", "textLength=\"200\" letter-spacing=\"5\"".into(), "Text length"),
        ("b11-chunks", "幅 250。途中に x の指定", "textLength=\"250\"".into(), "abc<tspan x=\"170\">def</tspan>"),
        (
            "b11-chunks-glyphs",
            "同じく、字も伸ばす",
            format!("textLength=\"250\" {all}"),
            "abc<tspan x=\"170\">def</tspan>",
        ),
        (
            "b11-nested",
            "全体が 300、中の tspan が 100",
            "textLength=\"300\"".into(),
            "ab<tspan textLength=\"100\">cde</tspan>fg",
        ),
        (
            "b11-tspan",
            "tspan だけ幅 100（字も伸ばす）",
            String::new(),
            "ab<tspan textLength=\"100\" lengthAdjust=\"spacingAndGlyphs\">cde</tspan>fg",
        ),
    ] {
        out.push(raw("B11", name, label, text(&attrs, inner), Rec::Chrome));
    }
}

fn b13(out: &mut Vec<Case>) {
    let paint = "<defs><linearGradient id=\"g\" x2=\"0\" y2=\"1\"><stop offset=\".5\" stop-color=\"#d00\"/>\
                 <stop offset=\".5\" stop-color=\"#06c\"/></linearGradient></defs>";
    for (name, label, family) in [
        ("b13-arial", "Arial（上半分が赤、下半分が青）", "Arial"),
        ("b13-helvetica", "Helvetica", "Helvetica"),
        ("b13-times", "Times", "Times"),
        ("b13-hoefler", "Hoefler Text", "'Hoefler Text'"),
    ] {
        let body = format!(
            "{paint}<text x=\"8\" y=\"62\" font-size=\"60\" style=\"font-family:{family}\" fill=\"url(#g)\">xgH 123</text>"
        );
        out.push(tall("B13", name, label, body, Rec::Chrome, 80));
    }
    let body = "<defs><filter id=\"f\" x=\"0\" y=\"0\" width=\"1\" height=\"1\"><feOffset/></filter></defs>\
                <text x=\"40\" y=\"62\" font-size=\"32\" style=\"font-family:Zapfino\" filter=\"url(#f)\">fghj</text>";
    out.push(tall(
        "B13",
        "b13-zapfino",
        "Zapfino（箱からはみ出す字）に、箱の大きさの filter",
        body.into(),
        Rec::Chrome,
        100,
    ));
}

fn b14(out: &mut Vec<Case>) {
    let tight = "font-family:Arial;letter-spacing:-20px";
    for (name, label, style, attrs, text) in [
        ("b14-fill", "塗りを半透明（fill-opacity）", tight, "fill-opacity=\".5\"", "OOO"),
        (
            "b14-stroke",
            "線を半透明（stroke-opacity）",
            tight,
            "fill=\"none\" stroke=\"#000\" stroke-width=\"6\" stroke-opacity=\".5\"",
            "OOO",
        ),
        ("b14-group", "文字の全体を半透明（opacity）", tight, "opacity=\".5\"", "OOO"),
        ("b14-arabic", "アラビア文字（字のつなぎ目が重なる）", "font-family:'Geeza Pro'", "fill-opacity=\".5\"", "سلام"),
    ] {
        let body = format!("<text x=\"8\" y=\"56\" font-size=\"60\" style=\"{style}\" {attrs}>{text}</text>");
        out.push(tall("B14", name, label, body, Rec::Chrome, 84));
    }
}

fn b15(out: &mut Vec<Case>) {
    for (name, value) in [("b15-auto", "auto"), ("b15-speed", "optimizeSpeed")] {
        let style = format!("font-family:Arial;text-rendering:{value}");
        out.push(line("B15", name, &format!("text-rendering: {value}"), &style, "Hamburgefonstiv 123", Rec::Chrome));
    }
}

fn b17(out: &mut Vec<Case>) {
    let word = "Hamburg";
    out.push(raw(
        "B17",
        "b17-negative",
        "font-size が −5（親は 20）",
        format!(
            "<g font-size=\"20\"><text x=\"8\" y=\"32\" font-size=\"-5\" style=\"font-family:Arial\">{word}</text></g>"
        ),
        Rec::Chrome,
    ));
    for (name, label, scale, size) in [
        ("b17-9000", "font-size 9000 を 1/300 に縮める（30 px）", 300, 9000),
        ("b17-30000", "font-size 30000 を 1/1000 に縮める（30 px）", 1000, 30000),
    ] {
        let body = format!(
            "<g transform=\"scale({})\"><text x=\"{}\" y=\"{}\" font-size=\"{size}\" style=\"font-family:Arial\">{word}</text></g>",
            1.0 / f64::from(scale),
            8 * scale,
            32 * scale
        );
        out.push(raw("B17", name, label, body, if size > 10000 { Rec::Resvg } else { Rec::Chrome }));
    }
}

fn b18(out: &mut Vec<Case>) {
    let filter = "<defs><filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"8\" y=\"8\" width=\"100\" height=\"30\">\
                  <feFlood flood-color=\"red\"/></filter></defs>";
    for (name, label, attrs, text) in [
        ("b18-empty", "空の text", "", ""),
        ("b18-space", "空白だけの text（畳まれて消える）", "", "  "),
        ("b18-preserved", "空白だけの text（xml:space=\"preserve\"）", "xml:space=\"preserve\"", "  "),
        ("b18-hidden", "見えない字（visibility: hidden）", "visibility=\"hidden\"", "abc"),
    ] {
        let body = format!(
            "{filter}<text x=\"8\" y=\"32\" font-size=\"26\" style=\"font-family:Arial\" filter=\"url(#f)\" {attrs}>{text}</text>"
        );
        out.push(raw("B18", name, label, body, Rec::Chrome));
    }
}

fn b19(out: &mut Vec<Case>) {
    let defs = "<defs><text id=\"r\">REF</text><filter id=\"b\"><feGaussianBlur stdDeviation=\"2\"/></filter>\
                <mask id=\"m\"><rect width=\"400\" height=\"60\" fill=\"#fff\" fill-opacity=\".4\"/></mask>\
                <clipPath id=\"c\"><rect width=\"400\" height=\"22\"/></clipPath></defs>";
    for (name, label, inner) in [
        ("b19-tref", "tref（ほかの場所の文字を引く、古い要素）", "abc <tref xlink:href=\"#r\"/> def"),
        ("b19-opacity", "tspan に opacity", "abc <tspan opacity=\".3\">REF</tspan> def"),
        ("b19-filter", "tspan に filter（ぼかし）", "abc <tspan filter=\"url(#b)\">REF</tspan> def"),
        ("b19-mask", "tspan に mask", "abc <tspan mask=\"url(#m)\">REF</tspan> def"),
        ("b19-clip", "tspan に clip-path", "abc <tspan clip-path=\"url(#c)\">REF</tspan> def"),
        ("b19-link", "文字の中の a に opacity", "abc <a opacity=\".3\">REF</a> def"),
    ] {
        let body = format!("{defs}<text x=\"8\" y=\"32\" font-size=\"26\" style=\"font-family:Arial\">{inner}</text>");
        out.push(raw("B19", name, label, body, Rec::Chrome));
    }
}

pub(crate) fn cases() -> Vec<Case> {
    let mut out = Vec::new();
    for add in [b1, b2, b3, b5, b6, b7, b8, b9, b10, b11, b13, b14, b15, b16, b17, b18, b19, b20, b21] {
        add(&mut out);
    }
    out
}
