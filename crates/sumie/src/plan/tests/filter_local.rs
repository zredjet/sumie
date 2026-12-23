//! 局所の面（回転・斜めの下の filter）の最後の写しの重みを、Chrome 159 の出力と照らす。

use super::filter_image::{check, doc64, rows, spread};
use super::*;

mod data;

/// sRGB に置いた画素（SourceGraphic か区画）は、画像と同じ 1/16 の重みの双線形（重みも和も切り捨て）で写し、Chrome と画素まで
/// 同じ（ぼかしは ±1）：8 つの変形・最後のプリミティブの種類・置く場所（filter の中身・要素を指す feImage・群・mask・marker）。pattern の
/// タイルの中でも、外に filter の中身の層があれば同じ（`in-TF`・`in-TFG`・`in-TFI`・`in-TIF`・
/// 要素を指す feImage と中身を重ねる `in-T-image`）。描く先で縮む面も、縁でない所は
/// 同じ（`squeezed-*`：領域が画面を覆う）。縮む向きの倍率が 0.8 より上（斜めなら 21.1002° まで）なら、縁も画素まで同じ
/// （`edge-under`：斜め 21°）。割り切れない拡大の下の直角の回しでは、画素が格子に乗り、隣の画素は混ざらない（`grid-*`）。
#[test]
fn stored_pixels_are_copied_with_sixteenths() {
    let bad = check(data::COPY);
    assert!(bad.is_empty(), "{bad:#?}");
    assert_eq!(data::COPY.len(), 34);
    // ぼかしと、縮めて回した面の 1 成分、割り切れない拡大の図形の縁だけは、値そのものの ±1 が残る
    let near = |n: &str| matches!(n, "blur" | "squeezed-squash" | "grid-quarter" | "grid-back");
    assert!(data::COPY.iter().all(|c| c.4 == u8::from(near(c.0))));
}

/// Chrome が矩形の被覆で切る縁（縮む向きの倍率が 0.8 を下回る面・ぼかし・feTile・値のまま通した要素の feImage）は、実数の重みのまま
/// （最大の差が 1/16 の重みより小さい）：中は画素まで同じで、縁の画素だけが違う（既知の差）。領域からはみ出して
/// 区画に置いてから折り返すタイル（`edge-tile-spill`）も同じ。しきい値の 0.8 は、上の側を `edge-under`、下の側を
/// `edge-solid`（斜め 21.2° のべた塗り）が見張る。ぼかし・タイル・要素の feImage の部分領域の縁は、値のまま通す段（feOffset・入り 1 つの
/// feMerge）で終わっても残る（`*-moved`・`edge-blur-merged`：縁を最後の部分領域だけで見分けると、最大の差が 33 → 41 に広がる）。
/// 縁の外まで重みが替わらないよう、違う成分の数も見る。
#[test]
fn covered_edges_keep_real_weights() {
    let bad = check(data::EDGE);
    assert!(bad.is_empty(), "{bad:#?}");
    let off = |c: &(&'static str, &str, &str, &str, u8)| (c.0, spread(&rows(c.2, c.1), c.3));
    let want = [
        ("edge-over", (7, 38)),
        ("edge-skewx", (12, 44)),
        ("edge-turned", (7, 65)),
        ("edge-squash", (18, 132)),
        ("edge-blur", (16, 35)),
        ("edge-tile", (25, 51)),
        ("edge-tile-spill", (25, 18)),
        ("edge-tile-near", (0, 0)),
        ("edge-solid", (12, 14)),
        ("image", (34, 50)),
        ("edge-blur-moved", (33, 65)),
        ("edge-blur-merged", (33, 60)),
        ("edge-tile-moved", (18, 66)),
        ("image-moved", (29, 23)),
    ];
    assert_eq!(data::EDGE.iter().map(off).collect::<Vec<_>>(), want);
}

/// 画素まで同じにはならないが、実数の重みのほうが近いもの：深さの上限で区画に置いた色の段（`chain`：32 段）と、要素を指す feImage
/// だけで終わる filter（`image-lone*`：Chrome は回した要素を描く先へ直に描き、層の画素を写さない。1/16 の重みでは最大 23）。
#[test]
fn values_closer_to_real_weights_keep_them() {
    let bad = check(data::NEAR);
    assert!(bad.is_empty(), "{bad:#?}");
    let most: Vec<(&str, u8)> = data::NEAR.iter().map(|c| (c.0, c.4)).collect();
    assert_eq!(most, [("chain", 5), ("image-lone", 18), ("image-lone-odd", 15)]);
}

/// 実数の重みで写すもの：pattern のタイルに直に置くもの（群・mask・marker・要素を指す feImage を挟んでも。`in-*`）と、どこでも、
/// 色の段・α だけのもの・空間の違う値を通したもの・linearRGB に置いた値・data: の画像の feImage（`raster-in` の縁は既知の差）。
#[test]
fn tiles_and_converted_values_are_copied_with_real_weights() {
    for cases in [data::FINE, data::IMGS] {
        let bad = check(cases);
        assert!(bad.is_empty(), "{bad:#?}");
    }
    assert_eq!((data::FINE.len(), data::IMGS.len()), (16, 2));
    assert!(data::FINE.iter().all(|c| c.4 <= 1));
    assert_eq!(data::IMGS[0].4, 1);
}

/// ほとんど整数の移動の写し（傾き・倍率と 1 の差・Chrome が写す層の左上の写り先と整数の差が .001 以下）は、重みを取らずに元の画素を
/// そのまま写す（`*-in`）。窓のすぐ外（`*-out`）はふつうの重み。中身を読まない値の点は利用者の座標の原点（`moved-*`：移動が回転の
/// 外か内か）。中身を読む値の点は中身と結果の広がりで動くので、どこでも窓の中のときだけ（`source-*`・`tile-in`・`cut-in`・
/// `blur-in`・`conv-in`。`source-part-out` はずらしの端数、`source-slope-out` は傾きが外）。色の段・linearRGB の値・pattern の
/// タイルの中も同じ。要素を指す feImage だけで終わるもの（`image-in`）は、Chrome が要素を描く先へ直に描くので、縦の細い線だけが違う
/// （既知の差）。最後の値に届かない塗りつぶし・画像（`unused-*`）は決めに入らない。
#[test]
fn copies_close_to_whole_moves_take_the_pixels_as_they_are() {
    let bad = check(data::WINDOW);
    assert!(bad.is_empty(), "{bad:#?}");
    assert_eq!(data::WINDOW.len(), 23);
    let off: Vec<(&str, u8)> = data::WINDOW.iter().filter(|c| c.4 > 0).map(|c| (c.0, c.4)).collect();
    assert_eq!(off, [("linear-in", 1), ("image-in", 6)]);
}

/// 窓に入るかが点（Chrome が写す層の左上）しだいのもの（中身を読む値と、端数の feOffset を通った値）は、実数の重みで写す：影の並び
/// （途中の値の箱）・画面の縁に近い中身と画面の外まで広がる中身・外の切り抜き・回す中心のどれでも、Chrome との差は 1/16 の重みの内
/// （窓の中と決めてしまうと、外れたときの差は隣の画素との差そのものになる）。端数の feOffset を通った値は、倍率と傾きが窓の中なら、
/// ずれがどこも窓の外でも（`part-moved*`。1/16 の重みでは最大 6）。feFlood を混ぜた値（`flood*`：Chrome が写す層の左上が、塗りつぶしの
/// 箱の角へ動く）と、data: の画像のある filter（`raster*`：Chrome は画像を描く先へ直に写す）も。
#[test]
fn copies_whose_window_depends_on_the_layer_keep_real_weights() {
    let bad = check(data::MAYBE);
    assert!(bad.is_empty(), "{bad:#?}");
    assert_eq!(data::MAYBE.len(), 24);
    assert!(data::MAYBE.iter().all(|c| c.4 <= if c.0.starts_with("part") { 0 } else { 16 }));
}

/// 窓は、点のありうる箱のどこでも見る（64 × 40 の文書。傾き `k` の回しで、点の横の位置 × k が .001 を超えれば窓の外）：外の要る範囲
/// （キャンバス）・それより広い、中身に要る範囲・その 1 画素外。
#[test]
fn the_window_holds_over_every_box_the_layer_may_start_in() {
    let copy = |k: f64, prims: &str| {
        let src = doc64(
            "",
            &format!(
                "<filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"-80\" y=\"-60\" width=\"260\" height=\"160\" \
                 color-interpolation-filters=\"sRGB\">{prims}</filter>\
                 <g transform=\"matrix(1 {k} -{k} 1 0 0)\"><g filter=\"url(#f)\">{PLATE}</g></g>"
            ),
        );
        let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
        let t = d.build(&crate::fuzzing::fuzz_resources(), &Never).unwrap();
        t.plan(&RenderOptions::DEFAULT, &Never).unwrap().filters.as_slice()[0].copy
    };
    let (near, real, coarse) = (crate::filter::COPY_NEAR, crate::filter::COPY_REAL, crate::filter::COPY_SIXTEENTHS);
    // 中身に要る範囲は、キャンバスを写した箱（−1〜65）の 1 画素外（66）まで。その 1 画素外（67）も見る：66 × k と 67 × k の間に .001
    assert_eq!([0.0000148, 0.000015].map(|k| copy(k, MERGE)), [near, real]);
    // 左へ 40 ずらすと、中身に要る範囲は 106 まで
    let left = "<feOffset dx=\"-40\"/>";
    assert_eq!([0.0000092, 0.0000096].map(|k| copy(k, left)), [near, real]);
    // 中身を読まない、端数でずれた値：小さい部分領域でも、キャンバスの全体（1 画素外の 66 まで）で見る
    let part = "<feTurbulence baseFrequency=\".1\" x=\"2\" y=\"2\" width=\"9\" height=\"9\"/><feOffset dx=\"2.4\"/>";
    assert_eq!([0.000015, 0.0000153].map(|k| copy(k, part)), [near, real]);
    // 中身を読む値も、中身に要る範囲が小さいとき（小さい部分領域）は、キャンバスの全体で見る
    let little = "<feOffset x=\"2\" y=\"2\" width=\"9\" height=\"9\"/>";
    assert_eq!([0.0000148, 0.0000153].map(|k| copy(k, little)), [near, real]);
    // 中身を読まない値の点は利用者の原点に決まるので、傾きが窓の中ならいつも最近傍。feFlood があれば、点は箱のどこかになる
    let turb = "<feTurbulence baseFrequency=\".1\"/>";
    let tint = "<feTurbulence baseFrequency=\".1\" result=\"n\"/><feFlood/><feComposite in2=\"n\" operator=\"in\"/>";
    assert_eq!([turb, tint].map(|p| copy(0.0009, p)), [near, real]);
    assert_eq!([turb, tint].map(|p| copy(0.000001, p)), [near, near]);
    // data: の画像の届く値は、いつも実数の重み。画面の外にあって届かなければ、画像のないときと同じ
    let image = |x: i32| {
        "<feImage href=\"{img}\" x=\"{x}\" y=\"9\" width=\"16\" height=\"16\"/><feGaussianBlur stdDeviation=\"1\"/>"
            .replace("{img}", filter_image::IMAGE)
            .replace("{x}", &x.to_string())
    };
    assert_eq!([9, -70].map(|x| copy(0.000001, &image(x))), [real, near]);
    // 傾きが窓の外
    assert_eq!(["", part].map(|p| copy(0.0011, if p.is_empty() { MERGE } else { p })), [coarse; 2]);
}

/// 縮む面（倍率 0.8 未満）では、Chrome は最後の値の絵の縁も矩形の被覆で切る（ADR-246 (4)）。絵の箱が中身と同じ終わり方（`tight-*`：
/// 重ね 1 つ・絵のない値〔透明な塗りつぶし・指す先のない画像と外の画像の feImage・升に絵のないタイル〕との重ね・合成・ずらし・群・中の
/// filter）は、中身の縁を実数の重みで写す（被覆とは違う：既知の差）。
/// 箱が中身より広がる終わり方（`loose-*`：影・塗りつぶしとの重ねと混ぜ・clip で切った中身・miter の線・中の filter の外まである
/// 中身・離れた図形・marker の、切り取られて見えない中身）は 1/16 の重みのまま（縁の外は画素まで同じ）。`half-inner` は左が広く右が同じ。
#[test]
fn squeezed_copies_find_the_edges_of_the_last_value() {
    let bad = check(data::SNUG);
    assert!(bad.is_empty(), "{bad:#?}");
    let most: Vec<(&str, u8)> = data::SNUG.iter().map(|c| (c.0, c.4)).collect();
    // `tight-two`・`tight-group` は 2 つの図形の境、`loose-miter` は線の縁、`loose-clip` は clip の縁の濃さの差も入る
    let want = [
        ("tight-merge", 7),
        ("tight-clear", 7),
        ("tight-over", 7),
        ("tight-moved", 7),
        ("tight-two", 24),
        ("tight-group", 12),
        ("tight-inner", 17),
        ("half-inner", 6),
        ("loose-inner", 0),
        ("tight-iso", 35),
        ("loose-clip", 15),
        ("loose-miter", 13),
        ("loose-flood", 5),
        ("loose-shadow", 1),
        ("tight-missing", 7),
        ("tight-external", 7),
        ("tight-bare-tile", 7),
        ("tight-thin", 1),
        ("loose-blend", 5),
        ("tight-marker", 7),
        ("loose-marker", 0),
        ("loose-far", 0),
    ];
    assert_eq!(most, want);
}

/// 最初の filter の使いの、最後の値の箱（[`crate::filter::PlanFilter::tight`]）。変形は 2 つの軸の長さが 1 の斜め（局所の画素 = 利用者の
/// 単位。いちばん縮む向きは 0.447 倍）。
fn tight_of(transform: &str, prims: &str, body: &str) -> [i64; 4] {
    let src = doc64(
        "",
        &format!(
            "<filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"-90\" y=\"-80\" width=\"200\" height=\"190\">{prims}</filter>\
             <clipPath id=\"c\"><path d=\"M14 9H30V22H14Z\"/></clipPath><mask id=\"k\"><circle cx=\"20\" cy=\"16\" r=\"6\" fill=\"#fff\"/></mask>\
             <clipPath id=\"e\" clip-path=\"url(#c)\"><circle cx=\"20\" cy=\"16\" r=\"6\"/><path d=\"M12 9L31 13L20 25Z\"/></clipPath>\
             <marker id=\"m\" markerUnits=\"userSpaceOnUse\" markerWidth=\"9\" markerHeight=\"9\" overflow=\"visible\"><path d=\"M-3 -5H6V4H-3Z\"/></marker>\
             <filter id=\"i\" filterUnits=\"userSpaceOnUse\" x=\"20\" y=\"9\" width=\"22\" height=\"13\"><feFlood/></filter>\
             <g transform=\"{transform}\"><g filter=\"url(#f)\">{body}</g></g>"
        ),
    );
    let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
    let t = d.build(&crate::fuzzing::fuzz_resources(), &Never).unwrap();
    let plan = t.plan(&RenderOptions::DEFAULT, &Never).unwrap();
    let b = plan.filters.as_slice()[0].tight;
    [b.x0, b.y0, b.x1, b.y1]
}

/// 中身の箱と最後の値の箱の手間は、見積もりの内（ADR-246 (5)）：描く範囲の外の図形（平らにしないので、箱の手間だけが残る）を
/// 節・区間・filter の段・入れ子を増やして並べ、縮む面・縮まない面の filter に置く。
#[test]
fn the_boxes_are_paid_within_the_estimates() {
    let line = |n: usize| {
        let points: String = (0..n).map(|i| format!("L{} {}", 900 + i % 7, i % 11)).collect();
        format!("<path d=\"M900 0{points}\" stroke=\"#000\"/>")
    };
    let steps = |n: usize| {
        "<feOffset dx=\"1\" result=\"a\"/><feMerge><feMergeNode/><feMergeNode in=\"a\"/><feMergeNode in=\"SourceGraphic\"/></feMerge>".repeat(n)
    };
    let filter = |id: &str, n: usize| {
        format!(
            "<filter id=\"{id}\" filterUnits=\"userSpaceOnUse\" x=\"-90\" y=\"-80\" width=\"200\" height=\"190\">{}</filter>",
            steps(n)
        )
    };
    let mut bad = Vec::new();
    for n in [1usize, 7, 40, 300, 3000] {
        let few = n.min(40);
        let bodies = [
            ("区間", line(n * 10)),
            ("節", line(3).repeat(n)),
            ("段", line(3)),
            ("clip", format!("<g clip-path=\"url(#c)\">{}</g>", line(n * 10))),
            ("mask", format!("<g mask=\"url(#k)\">{}</g>", line(n * 10))),
            ("marker", format!("<path d=\"M1 1{}\" marker-mid=\"url(#m)\"/>", "h1".repeat(n.min(300)))),
            (
                "入れ子",
                format!(
                    "{}{}{}",
                    "<g filter=\"url(#i)\">".repeat(few.min(12)),
                    line(n * 10),
                    "</g>".repeat(few.min(12))
                ),
            ),
            ("並べた入れ子", format!("<g filter=\"url(#i)\">{}</g>", line(5)).repeat(few)),
            ("use", format!("<g id=\"u\">{}</g>{}", line(n), "<use href=\"#u\"/>".repeat(few))),
        ];
        for (name, body) in &bodies {
            for t in [LEAN, "rotate(20)", "skewX(-50)"] {
                let src = doc64(
                    "",
                    &format!(
                        "{}{}<clipPath id=\"c\"><circle r=\"9\"/></clipPath><mask id=\"k\"><circle r=\"9\" fill=\"#fff\"/></mask>\
                         <marker id=\"m\" overflow=\"visible\">{}</marker>\
                         <g transform=\"{t}\"><g filter=\"url(#f)\">{body}</g></g>",
                        filter("f", if *name == "段" { few * 4 } else { 2 }),
                        filter("i", 1),
                        line(20),
                    ),
                );
                let mut data = vec![8u8, 128, 128, 0];
                data.extend_from_slice(src.as_bytes());
                let out = crate::fuzzing::render_ops_limited(
                    &data,
                    &crate::Resources::NONE,
                    &crate::limits::Limits::DEFAULT,
                    &crate::limits::RenderLimits::DEFAULT,
                );
                // `stroked`：断られずに描く段まで通った
                if out.check != crate::fuzzing::Check::Ok || !out.stroked {
                    bad.push(format!("{name} {n} {t}：{:?} {}", out.check, out.stroked));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

const LEAN: &str = "matrix(1 0 .8 .6 0 0)";
const MERGE: &str = "<feMerge><feMergeNode in=\"SourceGraphic\"/></feMerge>";
const PLATE: &str = "<rect x=\"10\" y=\"7\" width=\"24\" height=\"17\"/>";
const ALL: [i64; 4] = [-90, -80, 110, 110];

/// 中身の箱（`ink_box`）：線は、基本の図形なら太さの半分だけ、パスなら角（miter は miterlimit 倍）と端（四角い端は √2 倍）のゆとりまで
/// 広げる。描く範囲の外の図形も、群・clip・中の filter の中身も入る。
#[test]
fn the_box_of_the_content_keeps_the_room_for_corners() {
    let pen = |shape: &str, more: &str| format!("<{shape} stroke=\"#000\" stroke-width=\"4\" {more}/>");
    let none = PixelBox::EMPTY;
    let square = "path d=\"M10 7h24v17h-24z\"";
    for (body, want) in [
        (PLATE.to_owned(), [10, 7, 34, 24]),
        // 端の小数は外へ（.001 までは整数）
        ("<rect x=\"10.5\" y=\"7.0009\" width=\"24\" height=\"17.002\"/>".to_owned(), [10, 7, 35, 25]),
        (pen("rect x=\"10\" y=\"7\" width=\"24\" height=\"17\"", ""), [8, 5, 36, 26]),
        (pen("rect x=\"10\" y=\"7\" width=\"24\" height=\"17\" rx=\"3\"", "stroke-linecap=\"square\""), [8, 5, 36, 26]),
        (pen("circle cx=\"24\" cy=\"16\" r=\"10\"", ""), [12, 4, 36, 28]),
        (pen("ellipse cx=\"24\" cy=\"16\" rx=\"10\" ry=\"6\"", ""), [12, 8, 36, 24]),
        (pen(square, ""), [2, -1, 42, 32]),
        (pen(square, "stroke-miterlimit=\"1.5\""), [7, 4, 37, 27]),
        (pen(square, "stroke-linejoin=\"round\""), [8, 5, 36, 26]),
        (pen(square, "stroke-linejoin=\"bevel\" stroke-linecap=\"square\""), [7, 4, 37, 27]),
        // 直線 1 本は端だけを見る
        (pen("path d=\"M10 16H34\"", ""), [8, 14, 36, 18]),
        (pen("line x1=\"10\" y1=\"16\" x2=\"34\" y2=\"16\"", "stroke-linecap=\"square\""), [7, 13, 37, 19]),
        // 描く範囲の外・群・clip・中の filter（出力 ∪ 中身）・節の変形
        (format!("{PLATE}<rect x=\"-70\" y=\"-60\" width=\"4\" height=\"4\"/>"), [-70, -60, 34, 24]),
        (format!("<g opacity=\".5\">{PLATE}<circle cx=\"40\" cy=\"20\" r=\"6\"/></g>"), [10, 7, 46, 26]),
        (format!("<g clip-path=\"url(#c)\">{PLATE}</g>"), [10, 7, 34, 24]),
        (format!("<g filter=\"url(#i)\">{PLATE}</g>"), [10, 7, 42, 24]),
        (format!("<g clip-path=\"url(#e)\">{PLATE}</g>"), [10, 7, 34, 24]),
        (format!("<g mask=\"url(#k)\">{PLATE}</g>"), [10, 7, 34, 24]),
        (format!("<g mask=\"url(#k)\" opacity=\".5\"><g clip-path=\"url(#e)\">{PLATE}</g></g>"), [10, 7, 34, 24]),
        (format!("<g mask=\"url(#k)\"><g filter=\"url(#i)\">{PLATE}</g></g>"), [10, 7, 42, 24]),
        ("<path d=\"M10 7H34V24H10Z\" marker-start=\"url(#m)\"/>".to_owned(), [7, 2, 34, 24]),
        (format!("<g transform=\"scale(2 .5)\">{PLATE}</g>"), [20, 3, 68, 12]),
        // 整数への丸めは、節の座標と利用者の座標のそれぞれで外へ
        (format!("<g transform=\"translate(.5 .5)\">{PLATE}</g>"), [10, 7, 35, 25]),
        (
            pen("path d=\"M10.2 7H34\"", "transform=\"scale(1.5)\" stroke-width=\"1\"").replacen(
                " stroke-width=\"4\"",
                "",
                1,
            ),
            [13, 9, 53, 12],
        ),
        // 何も描かない中身
        (String::new(), [none.x0, none.y0, none.x1, none.y1]),
    ] {
        assert_eq!(tight_of(LEAN, MERGE, &body), want, "{body}");
    }
    // 局所の画素が利用者の単位の 2 倍の面：端数の図形は、利用者の単位の整数へ広げてから写す（局所の画素で丸めれば 21・15・69・49）
    let thin = "<rect x=\"10.6\" y=\"7.6\" width=\"23.6\" height=\"16.6\"/>";
    let at = |body: &str| tight_of(&format!("{LEAN} scale(2)"), MERGE, body);
    let whole = "<rect x=\"10\" y=\"7\" width=\"25\" height=\"18\"/>";
    assert_eq!(at(thin), at(whole));
    let [x0, y0, x1, y1] = at(whole);
    assert_eq!([x1 - x0, y1 - y0], [50, 36]);
    // 裏返しと 90° の回しは、箱の辺を入れ替えて写す
    let turned = |t: &str| tight_of(LEAN, MERGE, &format!("<g transform=\"{t}\">{PLATE}</g>"));
    assert_eq!(turned("scale(-1 1)"), [-34, 7, -10, 24]);
    assert_eq!(turned("scale(1 -1)"), [10, -24, 34, -7]);
    assert_eq!(turned("matrix(0 1 -1 0 0 0)"), [-24, 10, -7, 34]);
    // 大きさが 0 に丸まるまで縮めた中身と、幾何の箱の外へ出た中身は絵のない箱。箱より広い中身は部分領域まで
    assert_eq!(turned("scale(1e-30)"), [none.x0, none.y0, none.x1, none.y1]);
    assert_eq!(turned("scale(1e30)"), [none.x0, none.y0, none.x1, none.y1]);
    assert_eq!(turned("scale(1e30) translate(-20 -15)"), ALL);
}

/// 中身の箱は、節の変形と利用者の座標がどれだけ大きくても小さくても（割り算の商が ∞ や NaN になっても）、幾何の箱の内の、裏返らない箱
/// になる。
#[test]
fn the_box_of_the_content_stays_in_order_under_extreme_frames() {
    let src = doc64("", "<path d=\"M10 7H34V24H-10Z\" stroke=\"#000\" stroke-width=\"4\"/>");
    let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
    let tree = d.build(&crate::fuzzing::fuzz_resources(), &Never).unwrap();
    let n = &tree.nodes.as_slice()[0];
    let b = Budget::new(Stage::Plan, u64::MAX, u64::MAX, &Never);
    let g = crate::filter::GEOM;
    let sizes = [f64::from_bits(1), f64::MIN_POSITIVE, 1e-300, 1e-160, 1e-9, 1.0, 1e9, 1e160, 1e300, f64::MAX];
    let mut lost = 0;
    for kx in sizes {
        for ky in sizes {
            for a in sizes {
                for (c, e) in [(0.0, 0.0), (a, -a), (-a, f64::MAX), (1.0, f64::MIN)] {
                    for s in [1.0, -1.0] {
                        let t = Transform { a: s * a, b: c, c: -c, d: a, e, f: -e };
                        let user = Transform { a: kx, b: 0.0, c: 0.0, d: ky, e: -e, f: e };
                        let r = ink_box(n, tree.path(n), &t, &user, &b).unwrap();
                        assert!(g.x0 <= r.x0 && r.x0 <= r.x1 && r.x1 <= g.x1, "{r:?} {t:?} {user:?}");
                        assert!(g.y0 <= r.y0 && r.y0 <= r.y1 && r.y1 <= g.y1, "{r:?} {t:?} {user:?}");
                        lost += usize::from(!(a / kx).is_finite());
                    }
                }
            }
        }
    }
    // 商があふれる組も本当に通っている
    assert!(lost > 500, "{lost}");
}

/// 最後の値の箱（`light::last_box`）：中身の箱を前向きに運ぶ。最後の出力が中身からはみ出せば、中身の絵もそこまで広がる（ずらし・
/// ぼかしは 2 度運ぶ）。縮まない面と格子は限りなし。
#[test]
fn the_box_of_the_last_value_follows_the_chain() {
    let flood = |a: &str| format!("<feFlood flood-opacity=\"{a}\" result=\"n\"/>");
    let over = "<feMerge><feMergeNode in=\"n\"/><feMergeNode in=\"SourceGraphic\"/></feMerge>";
    let own = [10, 7, 34, 24];
    for (prims, want) in [
        (MERGE.to_owned(), own),
        (format!("{}{over}", flood("0")), own),
        (format!("{}{over}", flood(".5")), ALL),
        // 絵のない値（指す先のない画像・升に絵のないタイル）は広げない。升に絵があれば、敷いた所まで
        (format!("<feImage href=\"#none\" result=\"n\"/>{over}"), own),
        (
            format!(
                "<feOffset x=\"44\" y=\"30\" width=\"9\" height=\"7\"/><feTile x=\"-90\" y=\"-80\" width=\"200\" height=\"190\" result=\"n\"/>{over}"
            ),
            own,
        ),
        (
            format!(
                "<feOffset x=\"30\" y=\"20\" width=\"9\" height=\"7\"/><feTile x=\"-90\" y=\"-80\" width=\"200\" height=\"190\" result=\"n\"/>{over}"
            ),
            ALL,
        ),
        (format!("{}<feComposite in2=\"SourceGraphic\" operator=\"in\"/>", flood("1")), own),
        (format!("{}<feBlend in2=\"SourceGraphic\"/>", flood("1")), ALL),
        ("<feOffset dx=\"3\" dy=\"-2\"/>".to_owned(), [13, 3, 40, 22]),
        (format!("<feOffset dx=\"3\" result=\"n\"/>{over}"), [10, 7, 40, 24]),
        ("<feMorphology operator=\"dilate\" radius=\"2 1\"/>".to_owned(), [6, 5, 38, 26]),
        ("<feMorphology radius=\"2 1\"/>".to_owned(), [12, 8, 32, 23]),
        ("<feColorMatrix type=\"saturate\" values=\".5\"/>".to_owned(), own),
        ("<feColorMatrix values=\"1 0 0 0 0 0 1 0 0 0 0 0 1 0 0 0 0 0 1 .5\"/>".to_owned(), ALL),
        ("<feOffset x=\"12\" y=\"-9\" width=\"9\" height=\"20\"/>".to_owned(), [12, 7, 21, 11]),
    ] {
        assert_eq!(tight_of(LEAN, &prims, PLATE), want, "{prims}");
    }
    let g = crate::filter::GEOM;
    for t in ["", "scale(.5)", "rotate(30)", "skewX(21)"] {
        assert_eq!(tight_of(t, MERGE, PLATE), [g.x0, g.y0, g.x1, g.y1], "{t}");
    }
    assert_eq!(tight_of("skewX(45)", MERGE, PLATE)[0], 10);
    // 運びの手間は見積もりの式とちょうど同じ（計画の見積もりでは、ほかの余りに隠れて下回りが見えない）
    for (prims, n, ni) in [(MERGE.to_owned(), 1, 1), (format!("{}{over}", flood(".5")), 2, 2), (over.repeat(9), 9, 18)]
    {
        let src = doc64(
            "",
            &format!("<filter id=\"f\">{prims}</filter><g transform=\"{LEAN}\"><g filter=\"url(#f)\">{PLATE}</g></g>"),
        );
        let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
        let t = d.build(&crate::fuzzing::fuzz_resources(), &Never).unwrap();
        let plan = t.plan(&RenderOptions::DEFAULT, &Never).unwrap();
        let (mut own, ins) = (plan.fprims.as_slice().to_vec(), plan.finputs.as_slice());
        assert_eq!((own.len(), ins.len()), (n, ni), "{prims}");
        let b = Budget::new(Stage::Plan, u64::MAX, u64::MAX, &Never);
        crate::filter::light::last_box(&mut own, ins, PixelBox { x0: 10, y0: 7, x1: 34, y1: 24 }, &b).unwrap();
        assert_eq!(b.work(), crate::cost::last_box(n as u64, ni as u64), "{prims}");
    }
    // 見積もりは、縮む面だけでこの手間を足す：縮まない回しとの差が、プリミティブの数にこの式のとおり比例する
    let work = |transform: &str, n: usize| {
        let prims = "<feOffset dx=\"1\"/>".repeat(n);
        let src = doc64(
            "",
            &format!(
                "<filter id=\"f\">{prims}</filter><g transform=\"{transform}\"><g filter=\"url(#f)\">{PLATE}</g></g>"
            ),
        );
        let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
        let t = d.build(&crate::fuzzing::fuzz_resources(), &Never).unwrap();
        t.estimate(&RenderOptions::DEFAULT, &Never).unwrap().plan.work as i64
    };
    let extra = |n: usize| work(LEAN, n) - work("rotate(30)", n);
    assert_eq!(extra(33) - extra(1), (crate::cost::last_box(33, 33) - crate::cost::last_box(1, 1)) as i64);
}
