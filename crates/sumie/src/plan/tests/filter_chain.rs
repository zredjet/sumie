//! filter の並びの連鎖（M4 の単位 E1d。ADR-210）を、読む → 木 → 計画 → 描く の全体で確かめる：Chrome 158 の出力との照らし、
//! 同じプリミティブを 1 つにまとめた filter と同じ絵、描く段までの確かめ（`fuzzing::render_ops`：形の約束・見積もり ≥ 実際・
//! 範囲の一致）。

use super::filter_image::{check, doc64, draw};
use super::*;

mod data;

/// 並びは Chrome と同じ（ADR-210）：続く url の filter は 1 つの連鎖で、領域と既定の部分領域（と標準の入りを読む feTile の
/// タイル）は自分の型紙のもの、SourceGraphic は前の結果、SourceAlpha は前の結果の α（`RULES`）。並びに 2 つ以上あるときの
/// 領域が空か解けない url の filter は飛ばし、url 1 つだけなら要素を描かない（`SKIP`）。飛ばした filter は後ろの CSS の関数の
/// 色の空間を変えない（`SPACE`）。どれも画素まで同じ（ぼかしの縁の ±1 を除く）。回した連鎖の縁の差は、1 つにまとめた filter
/// でも同じに出る既知の差（`KNOWN`）。入れ子の svg・symbol の表示の領域は、生きた url の filter か blur()・drop-shadow() が
/// あれば切らず、色の関数と飛ばす url の filter だけなら切る（`VIEW`。ADR-210 (3)(d)）。pattern の中身と feImage の参照先の中身の、
/// 飛ばすだけの filter の群と不透明度の群の入れ子は 2 度畳む（`FOLD`。ADR-210 (3)(c)）。
#[test]
fn chains_match_chrome() {
    for (name, cases) in [
        ("rules", data::RULES),
        ("skip", data::SKIP),
        ("space", data::SPACE),
        ("known", data::KNOWN),
        ("view", data::VIEW),
        ("fold", data::FOLD),
    ] {
        let bad = check(cases);
        assert!(bad.is_empty(), "{name}：{bad:#?}");
    }
    for c in data::RULES.iter().chain(data::SKIP).chain(data::SPACE) {
        assert!(c.4 <= 1, "{}：許す差 {}", c.0, c.4);
    }
    // 飛ばす filter の組・表示の領域の切り取りの組・2 度の畳みの組は、どれも Chrome と画素まで同じ
    assert!(data::SKIP.iter().chain(data::VIEW).chain(data::FOLD).all(|c| c.4 == 0));
}

/// 中身（半透明のグラデーションの矩形と半透明の円）に filter の並び `attr` を掛けた 120 × 80 の文書（群の変形 `t`）。
fn doc(t: &str, defs: &str, attr: &str) -> String {
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"120\" height=\"80\"><defs>\
         <linearGradient id=\"gr\" x1=\"0\" y1=\"0\" x2=\"1\" y2=\"1\"><stop offset=\"0\" stop-color=\"#f40\" stop-opacity=\".9\"/>\
         <stop offset=\".5\" stop-color=\"#2c4\" stop-opacity=\".5\"/><stop offset=\"1\" stop-color=\"#14f\"/></linearGradient>\
         <rect id=\"t\" x=\"2\" y=\"2\" width=\"14\" height=\"10\" fill=\"#c33\" fill-opacity=\".8\"/>{defs}</defs>\
         <g transform=\"{t}\"><g {attr}><rect x=\"30\" y=\"18\" width=\"50\" height=\"36\" fill=\"url(#gr)\"/>\
         <circle cx=\"80\" cy=\"52\" r=\"13\" fill=\"#fc0\" fill-opacity=\".7\"/></g></g></svg>"
    )
}

/// 格子・回転・斜めの群の変形。
const FRAMES: [&str; 3] = ["", "rotate(23 60 40)", "matrix(1.3 .2 -.4 .9 10 5)"];

/// 大きな領域の filter の要素。
fn big(id: &str, attrs: &str, body: &str) -> String {
    format!(
        "<filter id=\"{id}\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"120\" height=\"80\" {attrs}>{body}</filter>"
    )
}

/// 並びは、同じプリミティブを 1 つにまとめた filter（SourceAlpha は前の結果に α だけを残す行列を掛けたもの）と画素まで同じ
/// （格子・回転・斜め。Chrome でも同じ組が画素まで同じ。ADR-210 (1)）：2 つ・色の空間の違う 2 つ・SourceAlpha を読む 2 つ目
/// （行列の空間はどちらでも）・α を変える 1 つ目・3 つ・間の CSS の関数・同じ型紙のくり返し・要素を指す feImage のある型紙の
/// くり返し・間の飛ばす filter。
#[test]
fn chains_equal_the_combined_filter() {
    let srgb = "color-interpolation-filters=\"sRGB\"";
    let (sat, off) = ("<feColorMatrix type=\"saturate\" values=\"2.5\"/>", "<feOffset dx=\"6\" dy=\"3\"/>");
    let blur = "<feGaussianBlur stdDeviation=\"1.5\"/>";
    let gamma = format!(
        "<feComponentTransfer {srgb}><feFuncR type=\"gamma\" exponent=\"1.7\"/><feFuncA type=\"linear\" slope=\".8\"/></feComponentTransfer>"
    );
    // SourceAlpha を読む影：`{a}` は α の入り、`{g}` は SourceGraphic の入り
    let shadow = "<feGaussianBlur {a} stdDeviation=\"2\"/><feOffset dx=\"4\" dy=\"4\" result=\"sh\"/><feMerge><feMergeNode in=\"sh\"/><feMergeNode {g}/></feMerge>";
    let own = shadow.replace("{a}", "in=\"SourceAlpha\"").replace("{g}", "in=\"SourceGraphic\"");
    let alpha =
        |space: &str| format!("<feColorMatrix in=\"r\" {space} values=\"0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 1 0\"/>");
    let after = |space: &str| format!("{}{}", alpha(space), shadow.replace("{a}", "").replace("{g}", "in=\"r\""));
    let fade = "<feComponentTransfer result=\"r\"><feFuncA type=\"linear\" slope=\".6\"/></feComponentTransfer>";
    let hue = format!("<feColorMatrix {srgb} type=\"hueRotate\" values=\"90\"/>");
    // 要素を指す feImage と、ずらした入りの重ね：`{g}` は入り、`{n}` は結果の名前の番号
    let image = "<feImage href=\"#t\" x=\"8\" y=\"6\" result=\"i{n}\"/><feOffset {g} dx=\"9\" dy=\"5\" result=\"o{n}\"/><feMerge result=\"m{n}\"><feMergeNode in=\"o{n}\"/><feMergeNode in=\"i{n}\"/></feMerge>";
    let img = |n: &str, g: &str| image.replace("{n}", n).replace("{g}", g);
    let zero = "<filter id=\"z\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"0\" height=\"80\"><feOffset/></filter>";
    // （名前, defs, 並び, まとめた 1 つの filter）
    let pairs: Vec<(&str, String, &str, &str)> = vec![
        (
            "2 つ",
            [big("a", "", &format!("{sat}{off}")), big("b", "", blur), big("w", "", &format!("{sat}{off}{blur}"))]
                .concat(),
            "url(#a) url(#b)",
            "url(#w)",
        ),
        (
            "linearRGB のあとの sRGB",
            [big("a", "", &format!("{sat}{off}")), big("b", "", &gamma), big("w", "", &format!("{sat}{off}{gamma}"))]
                .concat(),
            "url(#a) url(#b)",
            "url(#w)",
        ),
        (
            "SourceAlpha（α の行列は linearRGB）",
            [
                big("a", "", &format!("{sat}<feOffset dx=\"6\" dy=\"3\" result=\"r\"/>")),
                big("b", "", &own),
                big("w", "", &format!("{sat}<feOffset dx=\"6\" dy=\"3\" result=\"r\"/>{}", after(""))),
            ]
            .concat(),
            "url(#a) url(#b)",
            "url(#w)",
        ),
        (
            "SourceAlpha（α の行列は sRGB）",
            [
                big("a", "", &format!("{sat}<feOffset dx=\"6\" dy=\"3\" result=\"r\"/>")),
                big("b", "", &own),
                big("w", "", &format!("{sat}<feOffset dx=\"6\" dy=\"3\" result=\"r\"/>{}", after(srgb))),
            ]
            .concat(),
            "url(#a) url(#b)",
            "url(#w)",
        ),
        (
            "α を変える 1 つ目",
            [big("a", "", fade), big("b", "", &own), big("w", "", &format!("{fade}{}", after("")))].concat(),
            "url(#a) url(#b)",
            "url(#w)",
        ),
        (
            "3 つ",
            [
                big("a", "", &format!("{sat}{off}")),
                big("b", "", blur),
                big("c", "", &hue),
                big("w", "", &format!("{sat}{off}{blur}{hue}")),
            ]
            .concat(),
            "url(#a) url(#b) url(#c)",
            "url(#w)",
        ),
        (
            "間の CSS の関数",
            [
                big("a", "", &format!("{sat}{off}")),
                big("b", "", blur),
                big("w", "", &format!("{sat}{off}<feColorMatrix type=\"hueRotate\" values=\"90\"/>{blur}")),
            ]
            .concat(),
            "url(#a) hue-rotate(90deg) url(#b)",
            "url(#w)",
        ),
        (
            "同じ型紙のくり返し",
            [
                big("a", "", &format!("{sat}{off}{blur}")),
                big("w", "", &format!("{sat}{off}{blur}{sat}{off}{blur}{sat}{off}{blur}")),
            ]
            .concat(),
            "url(#a) url(#a) url(#a)",
            "url(#w)",
        ),
        (
            "feImage のある型紙のくり返し",
            [
                big("a", srgb, &img("", "in=\"SourceGraphic\"")),
                big("w", srgb, &format!("{}{}", img("1", "in=\"SourceGraphic\""), img("2", "in=\"m1\""))),
            ]
            .concat(),
            "url(#a) url(#a)",
            "url(#w)",
        ),
        (
            "feImage と SourceAlpha",
            [
                big("a", srgb, &img("", "in=\"SourceGraphic\"").replace("result=\"m\"", "result=\"r\"")),
                big("b", srgb, &own),
                big(
                    "w",
                    srgb,
                    &format!(
                        "{}{}",
                        img("", "in=\"SourceGraphic\"").replace("result=\"m\"", "result=\"r\""),
                        after("")
                    ),
                ),
            ]
            .concat(),
            "url(#a) url(#b)",
            "url(#w)",
        ),
        (
            "間の飛ばす filter",
            [big("a", "", &format!("{sat}{off}")), big("b", "", blur), zero.to_string()].concat(),
            "url(#z) url(#a) url(#z) url(#b) url(#z)",
            "url(#a) url(#b)",
        ),
    ];
    for (name, defs, list, one) in &pairs {
        for t in FRAMES {
            let a = draw(&doc(t, defs, &format!("style=\"filter: {list}\"")));
            let b = draw(&doc(t, defs, &format!("style=\"filter: {one}\"")));
            assert!(a == b, "{name} {t}");
            // 何か描いている（並びが丸ごと消えていない）
            assert!(a.0.iter().any(|&v| v != 0), "{name} {t}");
        }
    }
}

/// 飛ばす filter（並びに 2 つ以上あるときの、領域が空か解けない url の filter。ADR-210 (3)）：書かなかった並びと同じ絵。全部を
/// 飛ばせば効く filter のない群：描く命令が 1 つで不透明度が 1 なら filter なしと同じ絵、ほかは層のまま（Chrome と同じ：
/// グラデーションのディザの位置が層の左上からになるだけで、成分の差は 1 まで。不透明度は α に畳まない）。url 1 つだけ（前後の
/// 空白つきでも）なら要素を描かない。引けない url との組も 2 つの並び（飛ばして元のまま）。外接矩形の幅が 0 の線の、
/// objectBoundingBox の領域の filter も同じ。頭の CSS の関数の間の飛ばす filter も同じ（木を作る段は CSS の型紙を 2 つに切る：
/// 同じ層の区間にして、間で 8 ビットに置かない。色の関数だけなら回転・斜めの下でも描く先の画素ごと。E1d の 1 回目のレビューの
/// 重大）。
#[test]
fn skipped_filters_leave_the_list_as_if_unwritten() {
    let defs = [
        "<filter id=\"z\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"0\" height=\"80\" color-interpolation-filters=\"sRGB\"><feFlood flood-color=\"red\"/></filter>".to_string(),
        "<filter id=\"n\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"50\" height=\"-1\"><feFlood flood-color=\"red\"/></filter>".to_string(),
        "<filter id=\"e\"/>".to_string(),
        big("a", "", "<feOffset dx=\"7\" dy=\"-3\"/><feGaussianBlur stdDeviation=\"1\"/>"),
        big("l", "", "<feOffset/>"),
        big(
            "h",
            "",
            "<feGaussianBlur in=\"SourceAlpha\" stdDeviation=\"2\"/><feOffset dx=\"4\" dy=\"4\" result=\"sh\"/><feMerge><feMergeNode in=\"sh\"/><feMergeNode in=\"SourceGraphic\"/></feMerge>",
        ),
    ]
    .concat();
    let d = |list: &str| draw(&doc("", &defs, &format!("style=\"filter: {list}\"")));
    let plain = draw(&doc("", &defs, ""));
    let blank = |p: &(Vec<u8>, u32, u32)| p.0.iter().all(|&v| v == 0);
    assert!(!blank(&plain));
    for (list, same) in [
        ("url(#z) url(#a)", "url(#a)"),
        ("url(#a) url(#z)", "url(#a)"),
        ("url(#n) url(#a) url(#z) url(#e)", "url(#a)"),
        ("url(#z) blur(2px)", "blur(2px)"),
        ("invert(.4) url(#z) url(#a)", "invert(.4) url(#a)"),
        // 飛ばした filter（sRGB）は後ろの CSS の関数の空間を変えない：前の生きた url の filter（linearRGB）の結果の空間のまま
        ("url(#l) url(#z) blur(2px)", "url(#l) blur(2px)"),
    ] {
        assert!(d(list) == d(same), "{list}");
        assert!(d(list) != plain, "{list}");
    }
    // 頭の CSS の関数の間の飛ばす filter：書かなかった並び（CSS の型紙 1 つ）と同じ絵（格子・回転・斜め）。暗くして明るく戻す
    // 組は、間で 8 ビットに置くと色が粗くなる
    for (list, same) in [
        ("brightness(.02) url(#z) brightness(50)", "brightness(.02) brightness(50)"),
        ("sepia(.6) url(#z) saturate(1.8)", "sepia(.6) saturate(1.8)"),
        ("saturate(2) url(#z) invert(1) url(#a)", "saturate(2) invert(1) url(#a)"),
        ("opacity(.5) url(#z) invert(.8) url(#a)", "opacity(.5) invert(.8) url(#a)"),
        ("opacity(.5) url(#z) invert(.8) url(#h)", "opacity(.5) invert(.8) url(#h)"),
        ("invert(.7) url(#z) blur(1px) url(#n) hue-rotate(90deg)", "invert(.7) blur(1px) hue-rotate(90deg)"),
        ("blur(1px) url(#z) invert(.4) url(#a)", "blur(1px) invert(.4) url(#a)"),
        ("invert(.4) url(#z) blur(1px) url(#a) url(#z) invert(.2)", "invert(.4) blur(1px) url(#a) invert(.2)"),
        ("url(#z) brightness(.02) url(#z) url(#e) brightness(50) url(#z)", "brightness(.02) brightness(50)"),
    ] {
        for t in FRAMES {
            let at = |list: &str| draw(&doc(t, &defs, &format!("style=\"filter: {list}\"")));
            assert!(at(list) == at(same), "{t} {list}");
            assert!(at(list) != draw(&doc(t, &defs, "")), "{t} {list}");
        }
    }
    // 暗くして明るく戻す組は、filter なしの絵に近い（間で 8 ビットに置けば、成分は 50 の倍数に寄って最大 25 ほど違う）
    let near = d("brightness(.02) url(#z) brightness(50)");
    let far = near.0.iter().zip(&plain.0).map(|(x, y)| x.abs_diff(*y)).max().unwrap_or(0);
    assert!(far <= 2, "{far}");
    // 全部を飛ばす並び：どれも同じ絵。図形が 2 つの群は層のまま（filter なしとの差はディザの位置だけ）
    let all = ["url(#z) url(#z)", "url(#z) url(#n)", "url(#nope) url(#z)", "url(#z) url(#nope)", "url(#e) url(#z)"];
    let first = d(all[0]);
    let worst = |a: &(Vec<u8>, u32, u32), b: &(Vec<u8>, u32, u32)| {
        a.0.iter().zip(&b.0).map(|(x, y)| x.abs_diff(*y)).max().unwrap_or(0)
    };
    for list in all {
        assert!(d(list) == first, "{list}");
    }
    assert_eq!(worst(&first, &plain), 1);
    // 図形 1 つ（塗りだけ）は filter なしと同じ絵。不透明度が 1 未満なら層のまま（α に畳んだ filter なしの絵とはディザの分だけ違う）。
    // 塗りと線（描く命令が 2 つ）も層のまま
    let one = |attr: &str| {
        draw(&doc64(
            "",
            &format!(
                "<linearGradient id=\"gr\" x1=\"0\" y1=\"0\" x2=\"1\" y2=\"1\"><stop offset=\"0\" stop-color=\"#f40\" stop-opacity=\".9\"/><stop offset=\"1\" stop-color=\"#14f\" stop-opacity=\".4\"/></linearGradient>\
                 {defs}<rect x=\"9\" y=\"3\" width=\"30\" height=\"27\" fill=\"url(#gr)\" {attr}/>"
            ),
        ))
    };
    for list in all {
        assert!(one(&format!("style=\"filter: {list}\"")) == one(""), "{list}");
        assert!(
            one(&format!("transform=\"rotate(8)\" style=\"filter: {list}\"")) == one("transform=\"rotate(8)\""),
            "{list}"
        );
    }
    let (faded, plain_faded) = (one("opacity=\".6\" style=\"filter: url(#z) url(#z)\""), one("opacity=\".6\""));
    assert_eq!(worst(&faded, &plain_faded), 1);
    let (lined, plain_lined) = (
        one("stroke=\"#036\" stroke-opacity=\".5\" stroke-width=\"3\" style=\"filter: url(#z) url(#z)\""),
        one("stroke=\"#036\" stroke-opacity=\".5\" stroke-width=\"3\""),
    );
    assert_eq!(worst(&lined, &plain_lined), 1);
    // pattern の中身と feImage の参照先の中身では、不透明度つきでも filter のない群と同じ絵（α に畳む。Chrome と同じ）。mask の
    // 中身と use の影の木は、描く木と同じく層のまま（filter なしとはディザの分だけ違う。1 回目のレビュー）
    let grad = "<linearGradient id=\"gr\" x1=\"0\" y1=\"0\" x2=\"1\" y2=\"1\"><stop offset=\"0\" stop-color=\"#f40\" stop-opacity=\".9\"/><stop offset=\"1\" stop-color=\"#14f\" stop-opacity=\".4\"/></linearGradient>";
    let el = |attr: &str| {
        format!("<rect x=\"3\" y=\"2\" width=\"26\" height=\"15\" fill=\"url(#gr)\" opacity=\".6\" {attr}/>")
    };
    // 文脈：pattern の中身（群の中）・feImage の参照先の中身・mask の中身・use の影の木
    let wrap = |k: usize, e: &str| match k {
        0 => format!(
            "<pattern id=\"p\" width=\"32\" height=\"20\" patternUnits=\"userSpaceOnUse\"><g transform=\"translate(1 1)\">{e}</g></pattern><rect width=\"64\" height=\"40\" fill=\"url(#p)\"/>"
        ),
        1 => format!(
            "<defs><g id=\"u\">{e}</g></defs><filter id=\"fi\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"64\" height=\"40\"><feImage href=\"#u\"/></filter><rect width=\"64\" height=\"40\" filter=\"url(#fi)\"/>"
        ),
        2 => format!(
            "<mask id=\"m\" maskUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"64\" height=\"40\">{e}</mask><rect width=\"64\" height=\"40\" fill=\"#06c\" mask=\"url(#m)\"/>"
        ),
        _ => format!("<defs><g id=\"u\">{e}</g></defs><use href=\"#u\" x=\"4\" y=\"3\"/>"),
    };
    for (k, (name, folds)) in
        [("pattern", true), ("feImage", true), ("mask", false), ("use", false)].into_iter().enumerate()
    {
        let at = |attr: &str| draw(&doc64("", &format!("{grad}{defs}{}", wrap(k, &el(attr)))));
        let (with, without) = (at("filter=\"url(#z) url(#z)\""), at(""));
        assert!(!blank(&without), "{name}");
        assert_eq!(with == without, folds, "{name}");
        assert!(worst(&with, &without) <= 2, "{name}");
        // 効く filter が残れば畳まない（絵が変わる）
        assert!(at("filter=\"url(#z) url(#a)\"") != without, "{name}");
    }
    for list in ["url(#z)", "  url(#z)  ", "url(#n)", "url(#e)"] {
        assert!(blank(&d(list)), "{list}");
    }
    // 外接矩形の幅が 0 の線：objectBoundingBox の領域が解けない
    let line = |attr: &str| {
        draw(&doc64(
            "",
            &format!(
                "<filter id=\"o\"><feOffset dx=\"3\"/></filter><filter id=\"u\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"64\" height=\"40\"><feOffset dx=\"9\"/></filter>\
                 <line x1=\"20\" y1=\"4\" x2=\"20\" y2=\"34\" stroke=\"#08f\" stroke-width=\"6\" {attr}/>"
            ),
        ))
    };
    assert!(blank(&line("filter=\"url(#o)\"")));
    assert!(line("filter=\"url(#o) url(#o)\"") == line(""));
    assert!(line("filter=\"url(#o) url(#u)\"") == line("filter=\"url(#u)\""));
    assert!(line("filter=\"url(#u) url(#o)\"") == line("filter=\"url(#u)\""));
    assert!(line("filter=\"url(#u)\"") != line(""));
}

/// 絵の文脈（pattern の中身と feImage の参照先の中身）の 2 度の畳み（E1d の 2 回目のレビューの重大。ADR-210 (3)(c)）を、描いた
/// 絵どうしで確かめる。鎖は外から内へ：`G.x` は不透明度 x の filter のない群、`F1`・`F.x` は飛ばすだけの filter の群。
/// - 不透明度 1 の飛ばすだけの filter の群は、絵の文脈では書かなかったのと同じ：`G.8 F1` ≡ `G.8`、`F1 G.6` ≡ `G.6`、`F1 F1` ≡ 葉
/// - 2 度目の畳みと、いちばん内の不透明度つきの飛ばすだけの filter の群は 8 ビットの α：`G.7 F1` ≡ `F.7` で、実数の `G.7` とは違う。
///   単色の葉なら、fill-opacity を 179/255 にした葉と同じ
/// - 不透明度つきの飛ばすだけの filter の群は、2 度目では畳まない：`G.8 F1 F1` ≡ `F.8 F1`（層 .8 のまま）で、`G.8` とは違う
/// - 描く木では 1 度だけ：`G.8 F1` は層のまま（`G.8` とはグラデーションのディザの位置だけ違う）
/// - 飛ばすだけの filter の並びを持つ入れ子の svg は、譲る表示の領域の切り取りが残るので畳まない（filter なしの形と同じ絵）
#[test]
fn picture_contexts_fold_twice() {
    let defs = "<linearGradient id=\"gr\" x1=\"0\" y1=\"0\" x2=\"1\" y2=\"1\"><stop offset=\"0\" stop-color=\"#f40\" stop-opacity=\".9\"/><stop offset=\".5\" stop-color=\"#2c4\" stop-opacity=\".5\"/><stop offset=\"1\" stop-color=\"#14f\"/></linearGradient>\
                <filter id=\"z\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"0\" height=\"40\"><feOffset/></filter>";
    let grad = "<rect x=\"3\" y=\"2\" width=\"26\" height=\"15\" fill=\"url(#gr)\"/>";
    let solid =
        |fo: &str| format!("<rect x=\"3\" y=\"2\" width=\"26\" height=\"15\" fill=\"#c63\" fill-opacity=\"{fo}\"/>");
    let chain = |spec: &str, leaf: &str| {
        spec.split_whitespace().rev().fold(leaf.to_string(), |inner, k| {
            let (kind, op) = k.split_at(1);
            let op = if op == "1" { String::new() } else { format!(" opacity=\"{op}\"") };
            let fx = if kind == "F" { " filter=\"url(#z) url(#z)\"" } else { "" };
            format!("<g{op}{fx}>{inner}</g>")
        })
    };
    // 文脈：pattern の中身・feImage の参照先の中身・描く木
    let wrap = |ctx: usize, e: &str| match ctx {
        0 => format!(
            "{defs}<pattern id=\"p\" width=\"32\" height=\"20\" patternUnits=\"userSpaceOnUse\">{e}</pattern><rect width=\"64\" height=\"40\" fill=\"url(#p)\"/>"
        ),
        1 => format!(
            "{defs}<defs><g id=\"u\">{e}</g></defs><filter id=\"fi\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"64\" height=\"40\" color-interpolation-filters=\"sRGB\"><feImage href=\"#u\"/></filter><rect width=\"64\" height=\"40\" filter=\"url(#fi)\"/>"
        ),
        _ => format!("{defs}{e}"),
    };
    let worst = |a: &(Vec<u8>, u32, u32), b: &(Vec<u8>, u32, u32)| {
        a.0.iter().zip(&b.0).map(|(x, y)| x.abs_diff(*y)).max().unwrap_or(0)
    };
    for (ctx, name) in ["pattern", "feImage", "tree"].into_iter().enumerate() {
        let picture = ctx < 2;
        let at = |spec: &str, leaf: &str| draw(&doc64("", &wrap(ctx, &chain(spec, leaf))));
        for (k, leaf) in [grad.to_string(), solid("1")].into_iter().enumerate() {
            let g = |spec: &str| at(spec, &leaf);
            assert!(g("").0.iter().any(|&v| v != 0), "{name}");
            assert!(g("F1") == g(""), "{name}");
            // 不透明度 1 の飛ばすだけの filter の群：絵の文脈では書かなかったのと同じ（1 度目でも 2 度目でも外すだけ）。描く木では
            // 1 度だけなので層が残る（層に描いてから不透明度を掛けるので、成分の差は 2 まで）
            for (spec, same) in
                [("G.8 F1", "G.8"), ("F1 G.6", "G.6"), ("F1 G.7", "G.7"), ("F1 F1", ""), ("G.8 F1 G.6", "G.8 G.6")]
            {
                if picture {
                    assert!(g(spec) == g(same), "{name}：{spec}");
                } else {
                    assert!(worst(&g(spec), &g(same)) <= 2, "{name}：{spec}");
                }
            }
            // 描く木の `G.8 F1` は層のまま：グラデーションのディザの位置の分だけ `G.8` と違う
            if !picture && k == 0 {
                assert!(g("G.8 F1") != g("G.8"), "{name}");
            }
            // 8 ビットの α：`G.7 F1` ≡ `F.7`（描く木ではどちらも層 .7）。絵の文脈では実数の `G.7` と違う（.7 × 255 = 178.5 を
            // 179 に上げる）
            assert!(g("G.7 F1") == g("F.7"), "{name}");
            assert!(worst(&g("F.7"), &g("G.7")) <= 2, "{name}");
            // 不透明度つきの飛ばすだけの filter の群は、2 度目では畳まない（層 .8 のまま）
            assert!(g("F.8 G.6") == g("G.8 G.6"), "{name}");
            if picture {
                assert!(g("F.7") != g("G.7"), "{name}");
                assert!(g("G.8 F1 F1") == g("F.8 F1"), "{name}");
                assert!(g("G.8 G.7 F1") == g("G.8 F.7"), "{name}");
                assert!(g("G.8 F.6") == g("F.8 F.6"), "{name}");
            }
        }
        // 単色の葉：8 ビットの畳みは、fill-opacity を 179/255・(230 × 179 + 127) / 255 = 161/255 にした葉と同じ絵
        if picture {
            assert!(at("F.7", &solid("1")) == at("", &solid("0.70196078431372549")), "{name}");
            assert!(at("G.7 F1", &solid("1")) == at("", &solid("0.70196078431372549")), "{name}");
            assert!(at("F.7", &solid(".9")) == at("", &solid("0.63137254901960782")), "{name}");
            assert!(at("F.7", &solid("1")) != at("", &solid(".7")), "{name}");
        }
        // グラデーションの葉の `G.8 F1 F1` は層のまま：α に畳んだ `G.8` とは違う絵（ディザの位置の分だけ）
        assert!(at("G.8 F1 F1", grad) != at("G.8", grad), "{name}");
        // clip-path つきの群（3 回目のレビューの重大）：2 度目の畳みは切り取りの内側で畳む（切り取りは残る）。mask つきの群は
        // 畳まない。描く木では層のまま
        let clips = "<clipPath id=\"c\"><rect x=\"5\" y=\"3\" width=\"20\" height=\"12\"/></clipPath><mask id=\"mm\"><rect x=\"5\" y=\"3\" width=\"20\" height=\"12\" fill=\"#fff\"/></mask>";
        let zz = "filter=\"url(#z) url(#z)\"";
        let cc = "clip-path=\"url(#c)\"";
        for leaf in [grad.to_string(), solid("1")] {
            let at = |e: &str| draw(&doc64("", &wrap(ctx, &format!("{clips}{e}"))));
            let pairs = [
                // 外の不透明度の群に clip-path：飛ばすだけの filter の群を外して 8 ビットで畳む（clip-path の群の中の、不透明度つきの
                // 飛ばすだけの filter の群と同じ）
                (
                    format!("<g opacity=\".7\" {cc}><g {zz}>{leaf}</g></g>"),
                    format!("<g {cc}><g opacity=\".7\" {zz}>{leaf}</g></g>"),
                ),
                // 外の飛ばすだけの filter の群に clip-path：層を外すだけ
                (
                    format!("<g {zz} {cc}><g opacity=\".7\">{leaf}</g></g>"),
                    format!("<g {cc}><g opacity=\".7\">{leaf}</g></g>"),
                ),
                (format!("<g {zz} {cc}><g {zz}>{leaf}</g></g>"), format!("<g {cc}>{leaf}</g>")),
                // 引けない url の clip-path は書かなかったのと同じ
                (
                    format!("<g opacity=\".7\" clip-path=\"url(#nope)\"><g {zz}>{leaf}</g></g>"),
                    format!("<g opacity=\".7\" {zz}>{leaf}</g>"),
                ),
                (
                    format!("<g {zz}><g opacity=\".7\" clip-path=\"url(#nope)\">{leaf}</g></g>"),
                    format!("<g opacity=\".7\">{leaf}</g>"),
                ),
            ];
            for (k, (with, same)) in pairs.iter().enumerate() {
                assert!(at(with).0.iter().any(|&v| v != 0), "{name} {k}");
                if picture {
                    assert!(at(with) == at(same), "{name} {k}");
                } else {
                    assert!(worst(&at(with), &at(same)) <= 2, "{name} {k}");
                }
            }
            // mask つきの群は層のまま：中の飛ばすだけの filter の群があってもなくても同じ絵（どの文脈でも）
            let masked = |inner: &str| at(&format!("<g opacity=\".7\" mask=\"url(#mm)\">{inner}</g>"));
            assert!(masked(&format!("<g {zz}>{leaf}</g>")) == masked(&leaf), "{name}");
        }
        if picture {
            // 単色の葉：clip-path の中の 8 ビットの畳みは、fill-opacity 179/255 の葉と同じ絵
            let at = |e: &str| draw(&doc64("", &wrap(ctx, &format!("{clips}{e}"))));
            let folded = at(&format!("<g opacity=\".7\" {cc}><g {zz}>{}</g></g>", solid("1")));
            assert!(folded == at(&format!("<g {cc}>{}</g>", solid("0.70196078431372549"))), "{name}");
            assert!(folded != at(&format!("<g {cc}>{}</g>", solid(".7"))), "{name}");
        }
        // 引けない url の mask（4 回目のレビューの重大）：飛ばすだけの filter の群に付けたものは、飛ばすだけの filter の群 2 つと
        // 同じ絵（Chrome は層をもう 1 つ作る。どの文脈でも）。filter のない不透明度の群に付けたものは書かなかったのと同じ
        let mn = "mask=\"url(#nope)\"";
        for (k, leaf) in [grad.to_string(), solid("1")].into_iter().enumerate() {
            let at = |e: &str| draw(&doc64("", &wrap(ctx, e)));
            let f1 = |inner: &str| format!("<g {zz}>{inner}</g>");
            let mf = |inner: &str| format!("<g {mn} {zz}>{inner}</g>");
            let g7 = |inner: &str| format!("<g opacity=\".7\">{inner}</g>");
            let pairs = [
                (mf(&leaf), f1(&f1(&leaf))),
                (g7(&mf(&leaf)), g7(&f1(&f1(&leaf)))),
                (mf(&g7(&leaf)), f1(&f1(&g7(&leaf)))),
                (mf(&mf(&leaf)), f1(&f1(&f1(&f1(&leaf))))),
                (mf(&f1(&leaf)), f1(&f1(&f1(&leaf)))),
                (format!("<g opacity=\".7\" {mn}>{}</g>", f1(&leaf)), g7(&f1(&leaf))),
                (f1(&format!("<g opacity=\".7\" {mn}>{leaf}</g>")), f1(&g7(&leaf))),
            ];
            for (i, (with, same)) in pairs.iter().enumerate() {
                assert!(at(with).0.iter().any(|&v| v != 0), "{name} {i}");
                assert!(at(with) == at(same), "{name} {i}");
            }
            // 外の不透明度の群は層のまま：飛ばすだけの filter の群が 1 つのときの、8 ビットで畳んだ絵とは違う（グラデーションの葉）
            if picture && k == 0 {
                assert!(at(&g7(&mf(&leaf))) != at(&g7(&f1(&leaf))), "{name}");
            }
        }
        // 入れ子の svg：飛ばすだけの filter の並びがあってもなくても同じ絵（外の群は層のまま）
        let nested = |attr: &str| {
            let e = format!("<g opacity=\".8\"><svg width=\"32\" height=\"20\" {attr}>{grad}</svg></g>");
            draw(&doc64("", &wrap(ctx, &e)))
        };
        assert!(nested("filter=\"url(#z) url(#z)\"") == nested(""), "{name}");
    }
}

/// 木の段の塗りの不透明度の 8 ビット（`tree::paint_alpha8`。絵の文脈の 8 ビットの畳みが使う）は、計画がグラデーション・
/// pattern の塗りに使う値（[`crate::plan::opacity8`]）と同じ：0〜1 を 1/65,536 刻みと 1/255 の倍数とその両隣、範囲の外・数で
/// ない値。
#[test]
fn tree_paint_alpha_matches_the_plan() {
    let same = |o: f64| assert_eq!(crate::tree::paint_alpha8(o), u32::from(crate::plan::opacity8(o)), "{o}");
    for k in 0..=65_536u32 {
        same(f64::from(k) / 65_536.0);
    }
    for k in 0..=510u32 {
        let o = f64::from(k) / 510.0;
        for v in [o, f64::from_bits(o.to_bits().saturating_sub(1)), f64::from_bits(o.to_bits() + 1)] {
            same(v);
        }
    }
    for o in
        [f64::NAN, -0.0, -1.0, f64::NEG_INFINITY, 1.0 + f64::EPSILON, 2.0, f64::INFINITY, f64::MIN_POSITIVE, 5e-324]
    {
        same(o);
    }
}

/// 描く段までの確かめを通す文書：Chrome と照らした組と、長い連鎖・飛ばす filter の多い並び・同じ型紙のくり返し・feImage の
/// ある連鎖・入れ子・型紙の中の連鎖。
fn docs() -> Vec<String> {
    let mut v: Vec<String> = data::RULES
        .iter()
        .chain(data::SKIP)
        .chain(data::SPACE)
        .chain(data::KNOWN)
        .chain(data::FOLD)
        .map(|(_, inner, attrs, _, _)| doc64(attrs, inner))
        .collect();
    let srgb = "color-interpolation-filters=\"sRGB\"";
    let image = "<feImage href=\"#t\" x=\"8\" y=\"6\" result=\"i\"/><feOffset in=\"SourceGraphic\" dx=\"9\" dy=\"5\" result=\"o\"/><feMerge><feMergeNode in=\"o\"/><feMergeNode in=\"i\"/></feMerge>";
    let shadow = "<feGaussianBlur in=\"SourceAlpha\" stdDeviation=\"2\"/><feOffset dx=\"4\" dy=\"4\" result=\"sh\"/><feMerge><feMergeNode in=\"sh\"/><feMergeNode in=\"SourceGraphic\"/></feMerge>";
    let defs = [
        big("s", "", "<feOffset dx=\"1\" dy=\".5\"/>"),
        big("b", "", "<feGaussianBlur stdDeviation=\".6\"/>"),
        big("i", srgb, image),
        big("h", "", shadow),
        big("d", "", "<feDropShadow dx=\"2\" dy=\"2\" stdDeviation=\"1\" flood-color=\"#036\"/>"),
        "<filter id=\"z\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"0\" height=\"80\"><feOffset/></filter>".to_string(),
        "<filter id=\"o\"><feGaussianBlur stdDeviation=\"1\"/></filter>".to_string(),
    ]
    .concat();
    let rep = |s: &str, n: usize| vec![s; n].join(" ");
    v.extend([
        // 長い連鎖：同じ型紙を 40 回・ぼかしと影のくり返し・間に飛ばす filter を多く挟む
        doc("", &defs, &format!("style=\"filter: {}\"", rep("url(#s)", 40))),
        doc("rotate(12 60 40)", &defs, &format!("style=\"filter: {}\"", rep("url(#b) url(#h)", 6))),
        doc("", &defs, &format!("style=\"filter: {} url(#s) {} url(#h) {}\"", rep("url(#z)", 30), rep("url(#z)", 30), rep("url(#z)", 30))),
        doc("", &defs, &format!("style=\"filter: {}\"", rep("url(#z)", 80))),
        // 頭・間・末の CSS の関数と、畳まない頭の CSS の関数（別の層）
        doc("matrix(1.1 .2 -.3 .9 8 4)", &defs, "style=\"filter: invert(.3) url(#s) blur(1px) url(#h) drop-shadow(2px 2px 1px #036) url(#d) opacity(.8)\""),
        doc("", &defs, "style=\"filter: blur(1px) url(#h) url(#b)\""),
        doc("rotate(-9 60 40)", &defs, "style=\"filter: opacity(.6) url(#h) url(#h) saturate(2)\""),
        // 要素を指す feImage のある型紙のくり返し（層は区間の順に並ぶ）と、SourceAlpha を読む続き
        doc("", &defs, "style=\"filter: url(#i) url(#i) url(#i)\""),
        doc("rotate(17 60 40)", &defs, "style=\"filter: url(#i) url(#h) url(#i) grayscale(.5)\""),
        doc("", &defs, "style=\"filter: url(#z) url(#i) url(#z) url(#i)\""),
        // 頭の CSS の関数の間の飛ばす filter（CSS の型紙が続く層）：色の関数だけ（回した群でも画素ごと）・ぼかしを含むもの・
        // url の filter を畳むもの・長い並び
        doc("rotate(14 60 40)", &defs, "style=\"filter: sepia(.6) url(#z) saturate(1.8)\""),
        doc("matrix(1.2 .1 -.3 .9 6 2)", &defs, "style=\"filter: invert(.4) url(#z) blur(1px) url(#z) hue-rotate(90deg)\""),
        doc("rotate(-6 60 40)", &defs, "style=\"filter: saturate(2) url(#z) invert(1) url(#h) url(#z) opacity(.7)\""),
        doc("", &defs, "style=\"filter: opacity(.5) url(#z) invert(.8) url(#h)\""),
        doc("", &defs, &format!("style=\"filter: {}\"", rep("invert(.1) url(#z)", 60))),
        doc("rotate(5 60 40)", &defs, &format!("style=\"filter: {} url(#s)\"", rep("invert(.1) url(#z)", 30))),
        // 既定の領域（外接矩形から）の続き・影の広がる連鎖
        doc("", &defs, "style=\"filter: url(#s) url(#o) url(#d) url(#o)\""),
        // 入れ子：連鎖の群の中の連鎖の要素
        doc("", &format!("{defs}<filter id=\"q\" x=\"-1\" y=\"-1\" width=\"3\" height=\"3\"><feGaussianBlur stdDeviation=\"1.5\"/></filter>"), "style=\"filter: url(#q) url(#s)\"")
            .replace("<circle", "<circle filter=\"url(#h) url(#b) url(#i)\""),
        // pattern と marker の中身の連鎖、mask と clip-path のある要素の連鎖
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"120\" height=\"80\"><defs><rect id=\"t\" x=\"2\" y=\"2\" width=\"14\" height=\"10\" fill=\"#c33\"/>{defs}\
             <pattern id=\"p\" x=\"3\" y=\"5\" width=\"40\" height=\"30\" patternUnits=\"userSpaceOnUse\"><rect x=\"4\" y=\"4\" width=\"24\" height=\"18\" fill=\"#fc0\" filter=\"url(#s) url(#h) url(#i)\"/></pattern>\
             <marker id=\"mk\" markerWidth=\"30\" markerHeight=\"30\" refX=\"15\" refY=\"15\" markerUnits=\"userSpaceOnUse\" orient=\"auto\"><rect x=\"5\" y=\"5\" width=\"20\" height=\"20\" fill=\"#fc0\" filter=\"url(#b) url(#z) url(#h)\"/></marker>\
             <clipPath id=\"k\"><circle cx=\"60\" cy=\"40\" r=\"36\"/></clipPath><mask id=\"m\"><rect width=\"120\" height=\"60\" fill=\"#fff\"/></mask></defs>\
             <rect width=\"120\" height=\"50\" fill=\"url(#p)\"/><path d=\"M10 65 L60 60 L110 70\" fill=\"none\" stroke=\"#333\" marker-mid=\"url(#mk)\" marker-end=\"url(#mk)\"/>\
             <rect x=\"30\" y=\"20\" width=\"50\" height=\"40\" fill=\"#06c\" clip-path=\"url(#k)\" mask=\"url(#m)\" filter=\"url(#h) url(#s) url(#b)\"/></svg>"
        ),
    ]);
    v
}

/// どの文書も木を作れて、描く段までの確かめ（倍率と範囲を変える）を通る（木を作る段・計画・描く段の見積もり ≥ 実際と、範囲の
/// 描画の一致）。
#[test]
fn chain_documents_pass_the_render_checks() {
    for src in docs() {
        let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
        d.build(&crate::fuzzing::fuzz_resources(), &Never).unwrap_or_else(|e| panic!("{e:?} {src}"));
        for head in
            [[0u8, 0, 0, 0], [8, 0, 0, 0], [1, 37, 41, 0x35], [3, 200, 10, 0xf2], [5, 9, 99, 0x77], [15, 3, 2, 0]]
        {
            let mut data = head.to_vec();
            data.extend_from_slice(src.as_bytes());
            let out = crate::fuzzing::render_ops_limited(
                &data,
                &crate::fuzzing::fuzz_resources(),
                &crate::limits::Limits::DEFAULT,
                &crate::limits::RenderLimits::DEFAULT,
            );
            assert_eq!(out.check, crate::fuzzing::Check::Ok, "{head:?} {src}");
        }
    }
}

/// 範囲の見積もり自身の払い（見積もりの段の手間）は、連鎖の文書でも見積もりが `estimate_work` と比べる上限（`region_self`）の内。
#[test]
fn chain_region_estimates_fit_their_own_bound() {
    let open = RenderOptions {
        limits: RenderLimits { estimate_work: u64::MAX, ..RenderLimits::DEFAULT },
        ..RenderOptions::DEFAULT
    };
    for (k, src) in docs().iter().enumerate() {
        let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
        let t = d.build(&crate::fuzzing::fuzz_resources(), &Never).unwrap();
        let (_, _, tot) = t.estimate_with(&open, Quality::DEFAULT, &Never).unwrap();
        let plan = t.plan(&open, &Never).unwrap();
        let (w, h) = (plan.width, plan.height);
        for rect in [
            PixelRect { x: 0, y: 0, width: w, height: h },
            PixelRect { x: w / 3, y: h / 4, width: w / 3 + 1, height: h / 2 + 1 },
            PixelRect { x: w - 1, y: h - 1, width: 1, height: 1 },
        ] {
            let mut watch = crate::doc::Watch::default();
            plan.estimate_region_watch(rect, &Never, &mut watch).unwrap();
            assert!(
                watch.work <= tot.region_self,
                "{k} 件目 {rect:?}：範囲の見積もりの払い {} > 上限 {}",
                watch.work,
                tot.region_self
            );
        }
    }
}

/// 要素を指す feImage のある型紙をくり返す連鎖の手間は、同じプリミティブを 1 つにまとめた filter と同じ道を通る（feImage の層の
/// 始めごとに層の全体の幾何と後ろ向きを求め直すので、feImage の層の数 × 層のプリミティブの数に比例する：ADR-209 (5)。E1d は
/// 型紙のくり返しを 1 つの層に積むので、短い並びでここへ届く。E1d の 1 回目のレビューの中。ADR-210 (5)(d)）：その手間は
/// 見積もりに入っていて（計画の見積もりは、まとめた filter の値と区間ごとの決まった分しか違わない）、長い並びは見積もりの段が
/// 自分の手間の上限で安全に断る。
#[test]
fn repeated_image_chains_cost_like_the_combined_filter() {
    let unit = "<feImage href=\"#t\" x=\"4\" y=\"3\" result=\"i\"/><feOffset in=\"SourceGraphic\" dx=\"1\" result=\"o\"/><feMerge><feMergeNode in=\"o\"/><feMergeNode in=\"i\"/></feMerge>";
    let srgb = "color-interpolation-filters=\"sRGB\"";
    let chain =
        |n: usize| doc("", &big("i", srgb, unit), &format!("style=\"filter: {}\"", vec!["url(#i)"; n].join(" ")));
    let one = |n: usize| doc("", &big("i", srgb, &unit.repeat(n)), "style=\"filter: url(#i)\"");
    let tree = |src: &str| {
        let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
        d.build(&crate::fuzzing::fuzz_resources(), &Never).unwrap()
    };
    let open = RenderOptions {
        limits: RenderLimits { estimate_work: u64::MAX, ..RenderLimits::DEFAULT },
        ..RenderOptions::DEFAULT
    };
    let totals = |src: &str| tree(src).estimate_with(&open, Quality::DEFAULT, &Never).unwrap().2;
    let mut last = 0u64;
    for n in [6usize, 12, 24] {
        let (c, o) = (totals(&chain(n)), totals(&one(n)));
        // 連鎖はまとめた filter より、区間ごとの決まった分（計画は 500 ほど、範囲の見積もりは 70 ほど）だけ多い。描く段の手間は
        // 比べない（まとめた形の SourceGraphic は元の中身なので、最後の組のほかは結果に届かない）
        let k = n as u64;
        assert!(
            c.plan_work >= o.plan_work && c.plan_work - o.plan_work <= k * 1000,
            "{n}：{} と {}",
            c.plan_work,
            o.plan_work
        );
        assert!(
            c.region_self >= o.region_self && c.region_self - o.region_self <= k * 200,
            "{n}：{} と {}",
            c.region_self,
            o.region_self
        );
        // 並びを 2 倍にすると、計画の見積もりは 3 倍を超え 4 倍強まで（2 乗の項が主）
        if last != 0 {
            assert!(c.plan_work > last * 3 && c.plan_work < last * 9 / 2, "{n}：{} と {last}", c.plan_work);
        }
        last = c.plan_work;
    }
    // 描ける長さは、描く段までの確かめ（見積もり ≥ 実際・範囲の一致）を通る
    let mut data = vec![0u8; 4];
    data.extend_from_slice(chain(24).as_bytes());
    let out = crate::fuzzing::render_ops_limited(
        &data,
        &crate::fuzzing::fuzz_resources(),
        &crate::limits::Limits::DEFAULT,
        &crate::limits::RenderLimits::DEFAULT,
    );
    assert_eq!(out.check, crate::fuzzing::Check::Ok);
    // 長い並びは見積もりの段が断る（手間。計画・描く段には進まない）
    let est = tree(&chain(1000)).estimate(&RenderOptions::DEFAULT, &Never);
    assert!(
        matches!(est, Err(Error::Limit(l)) if l.resource == crate::error::Resource::Work && l.stage == Stage::Estimate),
        "{est:?}"
    );
}

/// 幾何の一時の置き場の容量（[`fx::fx_caps`]）は、層ごとの区間のプリミティブと入力の数の和の最大：どの層の幾何もその内で、
/// いちばん大きな層はちょうど（feDropShadow の広げた分と、前の結果の α を作る色の段を含む）。型紙が大きくても使いの連鎖が
/// 短ければ、和にはしない。
#[test]
fn scratch_caps_are_the_largest_chain() {
    let shadow = "<feGaussianBlur in=\"SourceAlpha\" stdDeviation=\"2\"/><feOffset dx=\"4\" dy=\"4\" result=\"sh\"/><feMerge><feMergeNode in=\"sh\"/><feMergeNode in=\"SourceGraphic\"/><feMergeNode in=\"SourceAlpha\"/></feMerge>";
    let defs = [
        big("s", "", "<feOffset dx=\"1\"/>"),
        big("h", "", shadow),
        big(
            "d",
            "",
            "<feDropShadow dx=\"2\" dy=\"2\" stdDeviation=\"1\"/><feDropShadow dx=\"-2\" dy=\"2\" stdDeviation=\"1\"/>",
        ),
        big("m", "", &format!("<feMerge>{}</feMerge>", "<feMergeNode in=\"SourceGraphic\"/>".repeat(9))),
        "<filter id=\"z\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"0\" height=\"80\"><feOffset/></filter>".to_string(),
    ]
    .concat();
    for (list, want) in [
        // feOffset 1 つ（入力 1）
        ("url(#s)", [1u64, 1]),
        // 影：プリミティブ 3・入力 5。続きの影は α の色の段を足す（プリミティブ 4・入力 6）
        ("url(#h)", [3, 5]),
        ("url(#s) url(#h)", [5, 7]),
        ("url(#h) url(#h) url(#h)", [11, 17]),
        // feDropShadow 2 つ：プリミティブ 6・入力 8
        ("url(#d)", [6, 8]),
        // CSS の関数（色の段 1 つずつ・drop-shadow は 3 つと入力 4）と、頭に畳む色の関数
        ("invert(.5) url(#s) blur(1px) drop-shadow(1px 1px 1px red) url(#h)", [10, 13]),
        // 畳まない頭の blur() は別の層：大きい方は url の層
        ("blur(1px) url(#m)", [1, 9]),
        // 飛ばす filter を挟んだ CSS の関数は 1 つの層の区間（和）。色の関数だけなら後ろの url の層に畳む
        ("invert(.5) url(#z) blur(1px) url(#z) invert(.2)", [3, 3]),
        ("invert(.5) url(#z) saturate(2) url(#s)", [3, 3]),
    ] {
        let src = doc("", &defs, &format!("style=\"filter: {list}\""));
        let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
        let t = d.build(&crate::fuzzing::fuzz_resources(), &Never).unwrap();
        let b = Budget::new(Stage::Estimate, u64::MAX, u64::MAX, &Never);
        let caps = fx::fx_caps(&t, &b).unwrap();
        assert_eq!(caps, want, "{list}");
        let mut most = [0u64; 2];
        for (i, u) in t.fuses.as_slice().iter().enumerate() {
            if u.segs == 0 {
                continue;
            }
            let (mut prims, mut inputs) = (MVec::new(&b), MVec::new(&b));
            let m = Transform::IDENTITY;
            crate::filter::geometry(&t, i as u32, &m, [1.0, 1.0], &mut prims, &mut inputs, &b).unwrap();
            most = [most[0].max(prims.len() as u64), most[1].max(inputs.len() as u64)];
        }
        assert_eq!(caps, most, "{list}");
    }
}
