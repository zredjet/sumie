//! feImage（要素を指すもの・data: の画像。M4 の単位 E1c。ADR-209）を、読む → 木 → 計画 → 描く の全体で確かめる：Chrome 158 の
//! 出力との照らし、`<use>` と同じ絵、描く段までの確かめ（`fuzzing::render_ops`：形の約束・見積もり ≥ 実際・範囲の一致）。

use super::*;

mod data;

/// 文書を描いた乗算済みの RGBA8 と大きさ（試しの画像はファズのデコーダで読む）。
pub(super) fn draw(src: &str) -> (Vec<u8>, u32, u32) {
    let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
    let t = d.build(&crate::fuzzing::fuzz_resources(), &Never).unwrap_or_else(|e| panic!("{e:?} {src}"));
    let plan = t.plan(&RenderOptions::DEFAULT, &Never).unwrap();
    let (w, h) = (plan.width, plan.height);
    let mut px = vec![0u8; (w * h * 4) as usize];
    plan.render(&mut PixmapMut::new(&mut px, w, h, (w * 4) as usize).unwrap(), &Never).unwrap();
    (px, w, h)
}

/// 試しの画像（16 × 16。ファズのデコーダが読む data: の URL）。
pub(super) const IMAGE: &str = data::IMG;

/// 64 × 40 の文書（svg の属性 `attrs`・中身 `inner`）。
pub(super) fn doc64(attrs: &str, inner: &str) -> String {
    format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"64\" height=\"40\" {attrs}>{inner}</svg>")
}

/// 乗算済みの 1 画素を、PNG に書くときの乗算を外す式と掛け直す式で往復させる（Chrome の値は乗算を外した PNG から読んで
/// 掛け直したもの）。
fn png_round_trip(p: &[u8]) -> [u8; 4] {
    let a = u32::from(p[3]);
    let c = |v: u8| {
        if a == 0 {
            return 0;
        }
        let d = ((u32::from(v) * 255 + a / 2) / a).min(255);
        ((d * a + 127) / 255) as u8
    };
    [c(p[0]), c(p[1]), c(p[2]), p[3]]
}

/// 64 × 40 の文書の 6 行（y = 5・9・12・16・21・27）を、PNG の往復を通して 16 進で。
pub(super) fn rows(attrs: &str, inner: &str) -> String {
    let (px, w, h) = draw(&doc64(attrs, &inner.replace("{img}", data::IMG)));
    assert_eq!((w, h), (64, 40));
    [5usize, 9, 12, 16, 21, 27]
        .iter()
        .flat_map(|&y| px[y * 64 * 4..(y + 1) * 64 * 4].chunks(4).flat_map(png_round_trip).collect::<Vec<u8>>())
        .map(|v| format!("{v:02x}"))
        .collect()
}

/// 成分の差の最大と、違う成分の数。
pub(super) fn spread(got: &str, want: &str) -> (u8, usize) {
    let bytes = |s: &str| -> Vec<u8> {
        (0..s.len() / 2).map(|i| u8::from_str_radix(s.get(i * 2..i * 2 + 2).unwrap(), 16).unwrap()).collect()
    };
    let (a, b) = (bytes(got), bytes(want));
    assert_eq!(a.len(), b.len());
    let d: Vec<u8> = a.iter().zip(&b).map(|(x, y)| x.abs_diff(*y)).collect();
    (d.iter().copied().max().unwrap_or(0), d.iter().filter(|&&v| v > 0).count())
}

/// データの組を Chrome の行と照らし、許す差を超えたものを返す。
pub(super) fn check(cases: &[(&str, &str, &str, &str, u8)]) -> Vec<String> {
    cases
        .iter()
        .filter_map(|(name, inner, attrs, want, most)| {
            let (worst, n) = spread(&rows(attrs, inner), want);
            (worst > *most).then(|| format!("{name}：最大 {worst}（許す差 {most}）・{n} 成分"))
        })
        .collect()
}

/// 要素を指す feImage は Chrome と同じ（ADR-209 (1)(2)）：参照先を `<use>` と同じに、filter を使う要素の座標系を部分領域の
/// 原点（書かなければ filter の領域の原点）へずらして描き、見える矩形をずらしたものと部分領域 ∩ filter の領域を、どちらも辺ごとに
/// 四捨五入した箱で切る（外へ丸めない：`sub-round-*`・`region-round*`。端数の縁の画素は反エイリアスなしに入るか外れる）。線・群の
/// 変形・不透明度・参照先の filter と clip-path・use・画像の要素・defs の外の参照先・objectBoundingBox の単位・既定の領域・
/// viewBox・群の変形の下・linearRGB の連鎖・2 つの feImage・SourceGraphic との重ね。端数のずらしと既定の領域（端数の原点）の
/// 矩形の縁、線の縁は ±1（反エイリアスの丸め）。`vis-*` は見える矩形の規則（ADR-209 (2)(b)）：参照先に大きな feFlood の filter を
/// 掛けて、層を切る箱をそのまま見る（パスの倍・移動と直線 1 つだけのパス・面積 0 の箱の和・hidden と display: none・入れ子の
/// svg の表示の領域）。
#[test]
fn element_images_match_chrome() {
    let bad = check(data::ELEM);
    assert!(bad.is_empty(), "Chrome と違う：\n{}", bad.join("\n"));
    // 端数に置かない組は画素まで同じ
    for name in [
        "origin",
        "xy",
        "sub-clip",
        "opacity-offset",
        "merge-source",
        "in-alpha",
        "two",
        "obb",
        "viewbox",
        "sub-round-up",
        "region-round",
        "region-round-blur",
    ] {
        let c = data::ELEM.iter().find(|c| c.0 == name).unwrap();
        assert_eq!(c.4, 0, "{name}");
    }
    // 見える矩形の箱は画素まで同じ
    let vis: Vec<_> = data::ELEM.iter().filter(|c| c.0.starts_with("vis-")).collect();
    assert_eq!(vis.len(), 10);
    assert!(vis.iter().all(|c| c.4 == 0));
}

/// data: の画像の feImage は Chrome と ±1（ADR-209 (3)）。写し方の決め（(3)(c)）：プリミティブの座標系の画素への写しが整数の
/// 移動に近ければ（倍率が両方の軸とも 1 ± 0.001 の内・置いた左上が整数 ± 0.001 の内）最近傍で元の画素を写し（`copy`・
/// `near-up`・`near-down`・`near-shift`。利用者の倍率が 2 倍・3 倍でも viewBox や群の縮小で描く先が等倍なら同じ：`unit-*`。辺は
/// 整数から 1/32 の内なら整数へ寄せる）、そうでなく利用者の倍率が両方の軸とも 1 を超えれば Mitchell の三次（1.0005 倍の端数の
/// 置き場 `near-frac-cubic`・拡大する viewBox の下 `near-viewbox-cubic`・描く先で等倍でも端数の置き場 `unit-viewbox-frac`）、
/// ほかは Skia の段の 3 線形（実数の重み）。描く矩形 = 置いた画像 ∩ 部分領域 ∩ 領域の縁は覆い、縁の外は写す部分の縁を延ばす
/// （slice・端数の領域）。meet・既定の部分領域・objectBoundingBox の単位・viewBox、決まった色との重ね・ずらしと feMerge・色の
/// 行列とタイル。linearRGB のぼかしは空間の変換の近似で ±2。
#[test]
fn raster_images_match_chrome() {
    let bad = check(data::RASTER);
    assert!(bad.is_empty(), "Chrome と違う：\n{}", bad.join("\n"));
    for c in data::RASTER {
        assert!(c.4 <= if c.0 == "linear-blur" { 2 } else { 1 }, "{}", c.0);
    }
    // 最近傍の写しは元の画素のまま（透明の画素も。縁の覆いも Chrome と同じ）
    let exact = [
        "copy",
        "near-up",
        "near-down",
        "near-shift",
        "unit-viewbox",
        "unit-group",
        "unit-meet",
        "unit-slice",
        "unit-third",
        "one-slice",
    ];
    for name in exact {
        let c = data::RASTER.iter().find(|c| c.0 == name).unwrap();
        assert_eq!(c.4, 0, "{name}");
    }
    // 三次の組は入っている（窓の外・端数の置き場）
    for name in ["near-frac-cubic", "near-viewbox-cubic", "unit-viewbox-frac"] {
        assert!(data::RASTER.iter().any(|c| c.0 == name), "{name}");
    }
}

/// 参照先：外接矩形（線を含む）が整数のもの（見える矩形を四捨五入した箱で切っても縁の画素が欠けない。ADR-209 (2)）。
const DEFS: &str = "<defs><circle id=\"c\" cx=\"40\" cy=\"30\" r=\"14\" fill=\"rgb(40,180,90)\"/>\
    <path id=\"r\" d=\"M30 20 L60 28 L52 40 L34 36 Z\" fill=\"rgb(200,60,30)\" transform=\"translate(3 -2)\"/>\
    <g id=\"g\" opacity=\".6\"><rect x=\"4\" y=\"6\" width=\"20\" height=\"12\" fill=\"#36c\"/><circle cx=\"20\" cy=\"18\" r=\"8\" fill=\"#c63\" stroke=\"#000\" stroke-width=\"2\"/></g></defs>";

fn doc120(inner: &str) -> String {
    format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"120\" height=\"80\">{DEFS}{inner}</svg>")
}

/// 要素を指す feImage は、同じずらしの `<use>` を層の箱で切った絵と画素まで同じ（Chrome でも同じ組。ADR-209 (1)）：部分領域で
/// 切る・自分の変形を持つ参照先・拡大した群の下・不透明度のある群・2 つの feImage の重ね・整数の feOffset。
#[test]
fn element_images_equal_use() {
    let region = "filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"120\" height=\"80\"";
    let target = "<rect x=\"20\" y=\"10\" width=\"80\" height=\"60\" fill=\"#fc0\" filter=\"url(#f)\"/>";
    let pairs = [
        (
            format!("<filter id=\"f\"><feImage href=\"#c\" x=\"30\" y=\"20\" width=\"50\" height=\"40\"/></filter>{target}"),
            "<clipPath id=\"k\"><rect x=\"30\" y=\"20\" width=\"50\" height=\"40\"/></clipPath><g clip-path=\"url(#k)\"><use href=\"#c\" x=\"30\" y=\"20\"/></g>".to_string(),
        ),
        (
            format!("<filter id=\"f\"><feImage href=\"#r\" x=\"10\" y=\"5\"/></filter>{target}"),
            "<clipPath id=\"k\"><rect x=\"12\" y=\"5\" width=\"94\" height=\"71\"/></clipPath><g clip-path=\"url(#k)\"><use href=\"#r\" x=\"10\" y=\"5\"/></g>".to_string(),
        ),
        (
            "<filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"70\" height=\"50\"><feImage href=\"#c\"/></filter><g transform=\"translate(10,5) scale(1.5)\"><rect x=\"10\" y=\"5\" width=\"50\" height=\"40\" fill=\"#fc0\" filter=\"url(#f)\"/></g>".to_string(),
            "<g transform=\"translate(10,5) scale(1.5)\"><clipPath id=\"k\"><rect x=\"0\" y=\"0\" width=\"70\" height=\"50\"/></clipPath><g clip-path=\"url(#k)\"><use href=\"#c\"/></g></g>".to_string(),
        ),
        (
            format!("<filter id=\"f\" {region}><feImage href=\"#g\" x=\"40\" y=\"30\"/></filter>{target}"),
            "<use href=\"#g\" x=\"40\" y=\"30\"/>".to_string(),
        ),
        (
            format!("<filter id=\"f\" {region} color-interpolation-filters=\"sRGB\"><feImage href=\"#c\" result=\"a\"/><feImage href=\"#g\" x=\"50\" y=\"20\" result=\"b\"/><feMerge><feMergeNode in=\"a\"/><feMergeNode in=\"b\"/></feMerge></filter>{target}"),
            "<use href=\"#c\"/><use href=\"#g\" x=\"50\" y=\"20\"/>".to_string(),
        ),
        (
            format!("<filter id=\"f\" {region}><feImage href=\"#c\" x=\"3\" y=\"2\"/><feOffset dx=\"14\" dy=\"-5\"/></filter>{target}"),
            "<use href=\"#c\" x=\"17\" y=\"-3\"/>".to_string(),
        ),
    ];
    for (fe, reference) in pairs {
        let (a, b) = (draw(&doc120(&fe)), draw(&doc120(&reference)));
        assert_eq!(a.1, 120);
        let n = a.0.chunks(4).zip(b.0.chunks(4)).filter(|(p, q)| p != q).count();
        assert_eq!(n, 0, "{fe}");
        assert!(a.0.chunks(4).filter(|p| p[3] != 0).count() > 300, "{fe}");
    }
}

/// 参照先（子孫・use の先・symbol の中も）に % の長さがあると、ずらしでなく「参照先の最も近い表示の領域 (0, 0, vw, vh) → 部分
/// 領域」の写し（軸ごとに 幅 ÷ vw・高さ ÷ vh。片方の軸だけ % でも両方）で描く（Chrome 158 と同じ。ADR-209 (1)(e)）：rect の
/// x・y・width・height（属性でも style でも）、計算した stroke-width・stroke-dasharray・stroke-dashoffset（受け継いだもの・型紙の
/// 外から受け継いだものも。線がなくても）、子孫・hidden の子孫、line、use の属性の x・y（CSS の x・y が長さで上書きしても
/// 数える。置き場は計算した値）、use の先、symbol（use に大きさがなければ 100%）、
/// 入れ子の svg（書かない大きさは 100%）、image。表示の領域は参照先の最も近いもの（viewBox があればその大きさ・入れ子の svg の
/// 中ならその viewBox）、写す先は filter の領域で切る前の部分領域（書かなければ領域・objectBoundingBox の単位・領域の外）。幅 0 は
/// 何も描かない。描かれない入れ子の svg（大きさ 0 以下・幅か高さが 0 の viewBox）の中の参照先（`in-svg-zero-*`・
/// `in-svg-negative-width`）の % の基準は 0 以上にした width・height（幅と高さが正の viewBox があればその大きさ）で、基準の幅か
/// 高さが 0 ならずらすだけ。見える矩形（`vis-*`）も同じ写しで写して辺ごとに四捨五入する。`not-*` は数えない形（em・
/// グラデーションの %・clipPath の中・display: none・要素の種類に合わないプロパティ・選ばれない switch の子・image が受け継いだ
/// stroke-width・子が上書きした stroke-width・use の CSS の x と y の %）：ずらすだけ。破線の端の縁は ±2（破線の縁の
/// 反エイリアス：feImage の外でも同じ）。
#[test]
fn percent_targets_map_like_chrome() {
    let bad = check(data::PCT);
    assert!(bad.is_empty(), "Chrome と違う：\n{}", bad.join("\n"));
    for c in data::PCT {
        assert!(c.4 <= if c.0 == "dash" { 2 } else { 1 }, "{}", c.0);
    }
    // 写した先が整数の組・見える矩形の箱・数えない形は画素まで同じ
    let exact = [
        "x-only",
        "style",
        "inherit",
        "inherit-outside",
        "child",
        "hidden",
        "symbol",
        "symbol-fixed",
        "svg",
        "svg-fixed",
        "viewbox",
        "in-svg-viewbox",
        "no-sub",
        "x-only-sub",
        "zero-width",
        "use-attr-under-css",
        "use-y-attr-under-css",
        "in-svg-zero-width",
        "in-svg-negative-width",
        "in-svg-zero-height",
        "in-svg-zero-viewbox",
        "in-svg-zero-width-viewbox",
    ];
    for name in exact {
        let c = data::PCT.iter().find(|c| c.0 == name).unwrap();
        assert_eq!(c.4, 0, "{name}");
    }
    let rest: Vec<_> = data::PCT.iter().filter(|c| c.0.starts_with("vis-") || c.0.starts_with("not-")).collect();
    assert_eq!(rest.len(), 14);
    assert!(rest.iter().all(|c| c.4 == 0));
    // 写しは参照先の % を表示の領域で解いてから掛ける：同じ写しの群の中の `<use>` を部分領域で切った絵と画素まで同じ
    let region = "filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"120\" height=\"80\"";
    let target = "<rect width=\"120\" height=\"80\" filter=\"url(#f)\"/>";
    let defs = "<defs><g id=\"p\"><rect x=\"10%\" y=\"20%\" width=\"60%\" height=\"50%\" fill=\"#c33\" stroke=\"#036\" stroke-width=\"4\"/><circle cx=\"60\" cy=\"40\" r=\"12\" fill=\"#3c3\"/></g></defs>";
    let pairs = [
        (
            format!(
                "{defs}<filter id=\"f\" {region}><feImage href=\"#p\" x=\"20\" y=\"10\" width=\"60\" height=\"40\"/></filter>{target}"
            ),
            format!(
                "{defs}<clipPath id=\"k\"><rect x=\"20\" y=\"10\" width=\"60\" height=\"40\"/></clipPath><g clip-path=\"url(#k)\"><g transform=\"translate(20 10) scale(.5)\"><use href=\"#p\"/></g></g>"
            ),
        ),
        // 縦横で違う倍率・部分領域が領域の外へはみ出す
        (
            format!(
                "{defs}<filter id=\"f\" {region}><feImage href=\"#p\" x=\"-30\" y=\"20\" width=\"240\" height=\"40\"/></filter>{target}"
            ),
            format!(
                "{defs}<clipPath id=\"k\"><rect x=\"0\" y=\"20\" width=\"120\" height=\"40\"/></clipPath><g clip-path=\"url(#k)\"><g transform=\"translate(-30 20) scale(2 .5)\"><use href=\"#p\"/></g></g>"
            ),
        ),
    ];
    for (fe, reference) in pairs {
        let doc = |inner: &str| {
            format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"120\" height=\"80\">{inner}</svg>")
        };
        let (a, b) = (draw(&doc(&fe)), draw(&doc(&reference)));
        let n = a.0.chunks(4).zip(b.0.chunks(4)).filter(|(p, q)| p != q).count();
        assert_eq!(n, 0, "{fe}");
        assert!(a.0.chunks(4).filter(|p| p[3] != 0).count() > 300, "{fe}");
    }
}

/// 参照先の中の `<image>` は、pattern のタイルの中の画像と同じ道（Skia の段の 3 線形・実数の重み。pixelated は段 0 の最近傍）で
/// 写す（Chrome 158 と ±1。ADR-209 (1)(f)）：端数の置き場・端数の部分領域・1.5 倍・3 倍・0.75 倍・半分・0.3125 倍・縦だけ 2 倍・
/// pixelated・変形と不透明度のある群の中・use の先・mask の中・marker の中・viewBox の下・ずらしの入り。素の `<image>` の道
/// （1/16 の重みの双線形・前もって縮める段）のままなら最大 15〜29 違う。slice が画像を切る（写す元の矩形が画像の全体でない）
/// 画像だけは素の `<image>` の道（`slice`・`slice-int`・`slice-min`・`slice-max`・`slice-down`・`slice-1x`・`slice-tiny`。
/// `plan::image::tile_path`）。縦横比が同じ slice（`slice-same`）と meet は切らないのでタイルの道。
#[test]
fn target_images_match_chrome() {
    let bad = check(data::IMAGE);
    assert!(bad.is_empty(), "Chrome と違う：\n{}", bad.join("\n"));
    assert_eq!(data::IMAGE.len(), 26);
    assert!(data::IMAGE.iter().all(|c| c.4 <= 1));
    assert_eq!(data::IMAGE.iter().filter(|c| c.0.starts_with("slice")).count(), 8);
    // slice で切られる画像は素の `<image>` の道：整数の置き場の同じ画像を直に描いた絵と画素まで同じ（タイルの道なら違う）
    let img = data::IMG;
    let cut = "width=\"30\" height=\"20\" preserveAspectRatio=\"xMidYMid slice\"";
    let f = "<filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"64\" height=\"40\"><feImage href=\"#t\" x=\"6\" y=\"4\"/></filter><rect width=\"64\" height=\"40\" filter=\"url(#f)\"/>";
    let direct = draw(&doc64("", &format!("<image href=\"{img}\" x=\"8\" y=\"5\" {cut}/>")));
    let layer = draw(&doc64("", &format!("<defs><image id=\"t\" href=\"{img}\" x=\"2\" y=\"1\" {cut}/></defs>{f}")));
    assert_eq!(direct.0, layer.0);
    assert!(layer.0.chunks(4).filter(|p| p[3] != 0).count() > 300);
    // 切らない slice（縦横比が同じ）はタイルの道：直に描いた絵と違う
    let same = "width=\"24\" height=\"24\" preserveAspectRatio=\"xMidYMid slice\"";
    let direct = draw(&doc64("", &format!("<image href=\"{img}\" x=\"8\" y=\"5\" {same}/>")));
    let layer = draw(&doc64("", &format!("<defs><image id=\"t\" href=\"{img}\" x=\"2\" y=\"1\" {same}/></defs>{f}")));
    let worst = direct.0.iter().zip(&layer.0).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
    assert!(worst >= 4, "切らない slice の画像が素の画像の道：最大の差 {worst}");
    // 素の `<image>` の道と値が違う（層の中だけ道を変えたことを見る）：整数の置き場に 1.5 倍で置いた同じ画像を直に描いた絵と
    // 比べる（縁は整数なので、差は写し方だけから出る）
    let direct = draw(&doc64(
        "",
        &format!("<image href=\"{img}\" x=\"10\" y=\"6\" width=\"24\" height=\"24\" preserveAspectRatio=\"none\"/>"),
    ));
    let layer = draw(&doc64(
        "",
        &format!(
            "<defs><image id=\"t\" href=\"{img}\" x=\"4\" y=\"2\" width=\"24\" height=\"24\" preserveAspectRatio=\"none\"/></defs><filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"64\" height=\"40\"><feImage href=\"#t\" x=\"6\" y=\"4\"/></filter><rect width=\"64\" height=\"40\" filter=\"url(#f)\"/>"
        ),
    ));
    let worst = direct.0.iter().zip(&layer.0).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
    assert!(worst >= 4, "層の中の画像が素の画像の道のまま：最大の差 {worst}");
    // pattern のタイルの中の同じ画像と画素まで同じ（整数の置き場。端数の置き場では縁だけ違う：層は見える矩形を辺ごとに
    // 四捨五入した箱で切り、タイルの縁は反エイリアス。Chrome も同じ）
    let tile = draw(&doc64(
        "",
        &format!(
            "<pattern id=\"p\" patternUnits=\"userSpaceOnUse\" width=\"64\" height=\"40\"><image href=\"{img}\" x=\"10\" y=\"6\" width=\"24\" height=\"24\" preserveAspectRatio=\"none\"/></pattern><rect width=\"64\" height=\"40\" fill=\"url(#p)\"/>"
        ),
    ));
    assert_eq!(tile.0, layer.0);
}

/// 画像を写す道の選び方（`plan::image::tile_path`。ADR-209 (1)(f)）：pattern のタイルの中はいつもタイルの道、要素を指す
/// feImage の層の中は slice で切られない画像だけタイルの道（切られる画像は素の `<image>` の道）、ほかは素の道。
#[test]
fn layer_images_pick_the_tile_path_unless_cropped() {
    use crate::plan::image::tile_path;
    let img = data::IMG;
    let rec = |attrs: &str| {
        let src = doc64("", &format!("<image href=\"{img}\" {attrs}/>"));
        let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
        let t = d.build(&crate::fuzzing::fuzz_resources(), &Never).unwrap();
        t.paints.as_slice()[0]
    };
    let cut = rec("width=\"30\" height=\"20\" preserveAspectRatio=\"xMidYMid slice\"");
    let whole = rec("width=\"30\" height=\"20\"");
    assert_eq!((cut.geom[4], whole.geom[4]), (1.0, 0.0));
    // (塗り, pattern のタイルの中か, feImage の層の中か)
    assert!(!tile_path(&cut, false, false) && !tile_path(&whole, false, false));
    assert!(tile_path(&cut, true, false) && tile_path(&whole, true, false));
    assert!(!tile_path(&cut, false, true) && tile_path(&whole, false, true));
    assert!(tile_path(&cut, true, true) && tile_path(&whole, true, true));
}

/// Chrome が別の道を通る既知の差（sumie は合わせない。ユーザーの判断。ADR-209 (4)・(1)(e)(f)）を Chrome 158 の行と照らして、
/// 差の幅を止める（許す差は測った 6 行の中の最大：絵の全体の最大は ADR に書く）。data: の画像（`KNOWN_RASTER`）：写す部分が
/// 端数の三次でない写し（`frac-source-*`・`sub-crop-0.75`）・三次の読みが 1 画素先へずれる列（`cubic-center-ulp`・
/// `cubic-crop-edge`）・三次のあとの 0 でないずらしを重ねが読む（`cubic-offset-*`）・最近傍の窓の内で三次のままになる置き方
/// （`near-window-cubic`）・端数のずらし（`frac-offset-composite`）。要素を指すもの（`KNOWN_ELEM`）：feImage を直に読む端数の
/// feOffset（`frac-offset*`）・Chrome だけが % の長さとして数える形（symbol と svg を指さない use の width と height・描く木に
/// 入らない節（幅 0 の入れ子の svg・逆にできない変形の節とその中）・属性の負の %）・slice で切られる画像の 1/16 の重みの境に
/// 乗る 1 列（`slice-weight-edge`）。数が変わったら（sumie の式を変えたら）ADR の数も直す。
#[test]
fn known_differences_stay_bounded() {
    let bad: Vec<String> = check(data::KNOWN_RASTER).into_iter().chain(check(data::KNOWN_ELEM)).collect();
    assert!(bad.is_empty(), "既知の差が広がった：\n{}", bad.join("\n"));
    let pinned = |cases: &[(&str, &str, &str, &str, u8)], want: &[(&str, u8)]| {
        let got: Vec<(&str, u8)> = cases.iter().map(|c| (c.0, c.4)).collect();
        assert_eq!(got, want);
    };
    pinned(
        data::KNOWN_RASTER,
        &[
            ("frac-source-half", 1),
            ("frac-source-0.75", 10),
            ("sub-crop-0.75", 10),
            ("cubic-center-ulp", 36),
            ("cubic-offset-composite", 19),
            ("cubic-offset-blend", 18),
            ("near-window-cubic", 44),
            ("cubic-offset-source", 20),
            ("cubic-crop-edge", 13),
            ("frac-offset-composite", 69),
        ],
    );
    pinned(
        data::KNOWN_ELEM,
        &[
            ("frac-offset", 128),
            ("frac-offset-xy", 191),
            ("frac-offset-viewbox", 128),
            ("use-size-percent", 255),
            ("unrendered-svg-percent", 255),
            ("negative-percent", 255),
            ("negative-radius-percent", 255),
            ("singular-transform-percent", 255),
            ("singular-group-percent", 255),
            ("slice-weight-edge", 16),
        ],
    );
    // 差は本当にある（Chrome と同じになった行は、合った側の組へ移す）：行の中の差が 1 を超える
    for c in data::KNOWN_RASTER.iter().chain(data::KNOWN_ELEM) {
        let (worst, _) = spread(&rows(c.2, c.1), c.3);
        assert!(worst == c.4 && (worst > 1 || c.0 == "frac-source-half"), "{}：{worst}", c.0);
    }
}

/// feImage を通る輪（ADR-202 (5)）：輪の中の要素の filter の辺を取り除き、その要素を filter なしで描く（警告。Chrome は輪の中の
/// 要素の filter を 2 回掛けて 3 回目に外す：既知の差。ADR-209 (2)(d)）。同じ filter を使う参照先・自分を指す filter を使う参照先・
/// 2 つと 3 つの filter を回る輪・use を通る輪は、参照先を filter なしで `<use>` した絵と画素まで同じ。
#[test]
fn cyclic_element_images_draw_the_target_unfiltered() {
    let region = "filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"120\" height=\"80\"";
    let target = "<rect x=\"20\" y=\"10\" width=\"80\" height=\"60\" fill=\"#fc0\" filter=\"url(#f)\"/>";
    let t =
        |filter: &str| format!("<rect id=\"t\" x=\"30\" y=\"16\" width=\"50\" height=\"40\" fill=\"#090\"{filter}/>");
    let reference = format!("<defs>{}</defs><use href=\"#t\"/>", t(""));
    let fe = format!("<filter id=\"f\" {region}><feImage href=\"#t\"/></filter>");
    let u = "<rect id=\"u\" x=\"5\" y=\"5\" width=\"30\" height=\"20\" fill=\"#06c\" filter=\"url(#h)\"/>";
    let cycles = [
        // 参照先が同じ filter を使う
        format!("{fe}<defs>{}</defs>{target}", t(" filter=\"url(#f)\"")),
        // 参照先が、自分を指す別の filter を使う
        format!(
            "{fe}<filter id=\"s\"><feImage href=\"#t\"/></filter><defs>{}</defs>{target}",
            t(" filter=\"url(#s)\"")
        ),
        // 2 つの filter を回る輪（f → t → h → u → f）
        format!(
            "{fe}<filter id=\"h\"><feImage href=\"#u\"/></filter><defs>{}<rect id=\"u\" x=\"5\" y=\"5\" width=\"30\" height=\"20\" fill=\"#06c\" filter=\"url(#f)\"/></defs>{target}",
            t(" filter=\"url(#h)\"")
        ),
        // 3 つの filter を回る輪（f → t → h → u → k → v → f）
        format!(
            "{fe}<filter id=\"h\"><feImage href=\"#u\"/></filter><filter id=\"k\"><feImage href=\"#v\"/></filter><defs>{}{}<rect id=\"v\" x=\"2\" y=\"2\" width=\"9\" height=\"9\" filter=\"url(#f)\"/></defs>{target}",
            t(" filter=\"url(#h)\""),
            u.replace("url(#h)", "url(#k)")
        ),
        // use を通る輪（f → w → t → f）
        format!(
            "<filter id=\"f\" {region}><feImage href=\"#w\"/></filter><defs>{}<use id=\"w\" href=\"#t\"/></defs>{target}",
            t(" filter=\"url(#f)\"")
        ),
    ];
    let want = draw(&doc120(&reference));
    assert!(want.0.chunks(4).filter(|p| p[3] != 0).count() == 2000);
    for src in &cycles {
        let whole = doc120(src);
        let d = crate::doc::parse(whole.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
        let tree = d.build(&crate::fuzzing::fuzz_resources(), &Never).unwrap();
        assert!(tree.report().warnings().any(|w| w.kind == crate::report::WarningKind::ReferenceCycle), "{src}");
        let got = draw(&whole);
        let n = got.0.chunks(4).zip(want.0.chunks(4)).filter(|(p, q)| p != q).count();
        assert_eq!(n, 0, "{src}");
    }
}

/// 描く段までの確かめを通す文書：Chrome と照らした組と、型紙の中・局所の面・入れ子・並びの feImage。
fn docs() -> Vec<String> {
    let mut v: Vec<String> = data::ELEM
        .iter()
        .chain(data::RASTER)
        .chain(data::PCT.iter().filter(|c| c.0 != "zero-width"))
        .chain(data::IMAGE)
        .chain(data::KNOWN_RASTER)
        .chain(data::KNOWN_ELEM)
        .map(|(_, inner, attrs, _, _)| doc64(attrs, &inner.replace("{img}", data::IMG)))
        .collect();
    let img = data::IMG;
    let fe = "<filter id=\"f\" x=\"-.2\" y=\"-.2\" width=\"1.4\" height=\"1.4\"><feImage href=\"#g\" x=\"2\" y=\"3\" result=\"i\"/><feGaussianBlur in=\"i\" stdDeviation=\"1.5\" result=\"b\"/><feMerge><feMergeNode in=\"SourceGraphic\"/><feMergeNode in=\"b\"/></feMerge></filter>";
    let ra = format!(
        "<filter id=\"q\" x=\"0\" y=\"0\" width=\"1\" height=\"1\"><feImage href=\"{img}\" preserveAspectRatio=\"xMidYMid slice\" result=\"i\"/><feComposite in=\"i\" in2=\"SourceAlpha\" operator=\"in\"/></filter>"
    );
    let rect = "<rect x=\"30\" y=\"20\" width=\"50\" height=\"40\" fill=\"#fc0\"";
    v.extend([
        // 回した群（局所の面）の中の要素を指す feImage と data: の画像
        doc120(&format!("{fe}{ra}<g transform=\"rotate(17 60 40)\">{rect} filter=\"url(#f)\"/></g><g transform=\"translate(10 5) skewX(20)\"><rect x=\"10\" y=\"40\" width=\"40\" height=\"30\" filter=\"url(#q)\"/></g>")),
        // 入れ子の filter：feImage の filter の要素が、ぼかしの群の中
        doc120(&format!("{fe}<filter id=\"o\" x=\"-1\" y=\"-1\" width=\"3\" height=\"3\"><feGaussianBlur stdDeviation=\"2\"/></filter><g filter=\"url(#o)\">{rect} filter=\"url(#f)\"/></g>")),
        // filter の並び：同じ url を 2 つ・CSS の関数とまぜる・inherit
        doc120(&format!("{fe}{ra}{rect} style=\"filter: url(#f) saturate(.5) url(#q) url(#f)\"/><g filter=\"url(#f)\"><rect x=\"5\" y=\"5\" width=\"20\" height=\"20\" filter=\"inherit\"/></g>")),
        // 参照先が feImage の filter を使う（層の中の層）と、参照先の中の clip-path・mask・pattern の塗り
        doc120(&format!("{fe}<defs><pattern id=\"p\" width=\"6\" height=\"6\" patternUnits=\"userSpaceOnUse\"><rect width=\"3\" height=\"3\" fill=\"#090\"/></pattern><clipPath id=\"k\"><circle cx=\"20\" cy=\"20\" r=\"14\"/></clipPath><mask id=\"m\"><rect width=\"40\" height=\"20\" fill=\"#fff\"/></mask><g id=\"t\"><rect x=\"2\" y=\"2\" width=\"36\" height=\"36\" fill=\"url(#p)\" clip-path=\"url(#k)\" mask=\"url(#m)\"/><rect x=\"10\" y=\"10\" width=\"12\" height=\"12\" fill=\"#06c\" filter=\"url(#f)\"/></g></defs><filter id=\"h\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"120\" height=\"80\"><feImage href=\"#t\" x=\"30\" y=\"10\"/></filter>{rect} filter=\"url(#h)\"/>")),
        // pattern と marker の中身の feImage の filter
        doc120(&format!("{fe}{ra}<pattern id=\"p\" x=\"3\" y=\"5\" width=\"40\" height=\"30\" patternUnits=\"userSpaceOnUse\"><rect x=\"4\" y=\"4\" width=\"24\" height=\"18\" fill=\"#fc0\" filter=\"url(#f)\"/><rect x=\"20\" y=\"12\" width=\"16\" height=\"16\" filter=\"url(#q)\"/></pattern><marker id=\"mk\" markerWidth=\"30\" markerHeight=\"30\" refX=\"15\" refY=\"15\" markerUnits=\"userSpaceOnUse\" orient=\"auto\"><rect x=\"5\" y=\"5\" width=\"20\" height=\"20\" fill=\"#fc0\" filter=\"url(#f)\"/></marker><rect width=\"120\" height=\"50\" fill=\"url(#p)\"/><path d=\"M10 65 L60 60 L110 70\" fill=\"none\" stroke=\"#333\" marker-mid=\"url(#mk)\" marker-end=\"url(#mk)\"/>")),
        // 参照先のない feImage・大きさ 0 の部分領域・領域の外へずらす・壊れた画像
        doc120(&format!("<filter id=\"e\"><feImage href=\"#none\" result=\"i\"/><feFlood flood-color=\"#0a0\" flood-opacity=\".5\" result=\"k\"/><feComposite in=\"k\" in2=\"i\" operator=\"out\"/></filter><filter id=\"z\"><feImage href=\"#g\" width=\"0\"/><feImage href=\"#g\" x=\"500\" y=\"-300\" result=\"far\"/><feImage href=\"data:image/x-sumie-fuzz;base64,BQQC\" result=\"bad\"/><feMerge><feMergeNode in=\"far\"/><feMergeNode in=\"bad\"/><feMergeNode in=\"SourceGraphic\"/></feMerge></filter>{rect} filter=\"url(#e)\"/><rect x=\"5\" y=\"5\" width=\"30\" height=\"30\" fill=\"#c0c\" filter=\"url(#z)\"/>")),
        // % の長さのある参照先（表示の領域 → 部分領域 の写し。ADR-209 (1)(e)）：幅 0 の部分領域（何も描かない）と SourceGraphic の
        // 重ね・回した群（局所の面）の中・拡大する viewBox の下の入れ子の svg の中の参照先・参照先の中の画像
        doc120(&format!("<defs><g id=\"pc\"><rect x=\"10%\" y=\"20%\" width=\"60%\" height=\"50%\" fill=\"#c33\" stroke=\"#036\" stroke-width=\"3%\" stroke-dasharray=\"8% 4%\"/><image href=\"{img}\" x=\"40%\" y=\"30%\" width=\"30%\" height=\"45%\" preserveAspectRatio=\"none\"/></g></defs>\
            <filter id=\"zw\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"120\" height=\"80\"><feImage href=\"#pc\" x=\"8\" y=\"6\" width=\"0\" height=\"20\" result=\"z\"/><feImage href=\"#pc\" x=\"10.5\" y=\"4.25\" width=\"70\" height=\"50\" result=\"i\"/><feMerge><feMergeNode in=\"SourceGraphic\"/><feMergeNode in=\"z\"/><feMergeNode in=\"i\"/></feMerge></filter>\
            <g transform=\"rotate(-8 60 40)\">{rect} fill-opacity=\".5\" filter=\"url(#zw)\"/></g>")),
        format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"120\" height=\"80\" viewBox=\"0 0 60 40\"><svg x=\"5\" y=\"4\" width=\"50\" height=\"30\" viewBox=\"0 0 200 120\"><symbol id=\"sy\" viewBox=\"0 0 20 20\"><image href=\"{img}\" width=\"20\" height=\"20\"/></symbol><defs><use id=\"pu\" href=\"#sy\"/></defs></svg>\
            <filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"60\" height=\"40\"><feImage href=\"#pu\" x=\"6.5\" y=\"3\" width=\"40\" height=\"30\"/><feGaussianBlur stdDeviation=\".6\"/></filter><rect width=\"60\" height=\"40\" filter=\"url(#f)\"/></svg>"),
        // 多くの feImage が同じ参照先を指す（層を filter の終わりまで残す山。色の空間を変えない：feMerge の入りごとの直しの
        // 見積もりでファズの上限を超えない）と、色の空間を直して重ねる少しの層
        doc120(&format!("<filter id=\"n\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"120\" height=\"80\" color-interpolation-filters=\"sRGB\">{}<feMerge>{}</feMerge></filter>{rect} filter=\"url(#n)\"/>",
            (0..12).map(|i| format!("<feImage href=\"#g\" x=\"{}\" y=\"{}\" width=\"30\" height=\"28\" result=\"r{i}\"/>", i * 7, i * 4)).collect::<String>(),
            (0..12).map(|i| format!("<feMergeNode in=\"r{i}\"/>")).collect::<String>())),
        doc120(&format!("<filter id=\"n\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"60\" height=\"40\">{}<feMerge>{}</feMerge></filter>{rect} filter=\"url(#n)\"/>",
            (0..3).map(|i| format!("<feImage href=\"#g\" x=\"{}\" y=\"{}\" result=\"r{i}\"/>", i * 9, i * 5)).collect::<String>(),
            (0..3).map(|i| format!("<feMergeNode in=\"r{i}\"/>")).collect::<String>())),
        // feImage を通る輪（ADR-202 (5)。輪の中の要素は filter なしで描く）：自分を指す・同じ filter を使う参照先・2 つの filter を
        // 回る輪と 2 つの feImage・use を通る輪・祖先を指す
        doc120("<filter id=\"s\"><feImage href=\"#me\"/></filter><rect id=\"me\" x=\"70\" y=\"5\" width=\"40\" height=\"20\" fill=\"#06c\" filter=\"url(#s)\"/>\
            <filter id=\"a\"><feImage href=\"#t\"/></filter><filter id=\"b\"><feImage href=\"#w\"/></filter>\
            <defs><rect id=\"t\" x=\"20\" y=\"10\" width=\"40\" height=\"30\" fill=\"#090\" filter=\"url(#a)\"/><use id=\"w\" href=\"#t\"/></defs>\
            <rect x=\"10\" y=\"5\" width=\"50\" height=\"40\" fill=\"#c00\" filter=\"url(#a)\"/><rect x=\"60\" y=\"30\" width=\"50\" height=\"40\" fill=\"#c00\" filter=\"url(#b)\"/>"),
        doc120("<filter id=\"a\"><feImage href=\"#t\" result=\"x\"/><feImage href=\"#v\" result=\"y\"/><feMerge><feMergeNode in=\"x\"/><feMergeNode in=\"y\"/></feMerge></filter>\
            <filter id=\"b\"><feImage href=\"#u\"/></filter><filter id=\"k\"><feImage href=\"#v\"/></filter>\
            <defs><rect id=\"t\" x=\"20\" y=\"10\" width=\"40\" height=\"30\" fill=\"#090\" filter=\"url(#b)\"/><rect id=\"u\" x=\"30\" y=\"20\" width=\"40\" height=\"30\" fill=\"#06c\" filter=\"url(#k)\"/>\
            <rect id=\"v\" x=\"5\" y=\"5\" width=\"30\" height=\"20\" fill=\"#fc0\" filter=\"url(#a)\"/></defs><rect x=\"10\" y=\"5\" width=\"100\" height=\"70\" fill=\"#c00\" filter=\"url(#a)\"/>"),
        doc120("<filter id=\"a\"><feImage href=\"#up\"/></filter><g id=\"up\"><rect x=\"10\" y=\"5\" width=\"60\" height=\"50\" fill=\"#c00\" filter=\"url(#a)\"/><rect x=\"40\" y=\"30\" width=\"30\" height=\"30\" fill=\"#06c\"/></g>"),
        // 大きく拡大する data: の画像（三次。写す部分は画像の 1 画素より小さい）
        doc120(&format!("<filter id=\"big\" filterUnits=\"userSpaceOnUse\" x=\"10\" y=\"10\" width=\"100\" height=\"60\"><feImage href=\"{img}\" x=\"-2000\" y=\"-1500\" width=\"4000\" height=\"3000\" preserveAspectRatio=\"none\"/></filter><rect width=\"120\" height=\"80\" filter=\"url(#big)\" opacity=\".5\"/>")),
    ]);
    v
}

/// どの文書も木を作れて、描く段までの確かめ（倍率と範囲を変える）を通る。
#[test]
fn feimage_documents_pass_the_render_checks() {
    for src in docs() {
        let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
        d.build(&crate::fuzzing::fuzz_resources(), &Never).unwrap_or_else(|e| panic!("{e:?} {src}"));
        for head in [
            [0u8, 0, 0, 0],
            [8, 0, 0, 0],
            [1, 37, 41, 0x35],
            [3, 200, 10, 0xf2],
            [8, 128, 128, 0x33],
            [5, 9, 99, 0x77],
            [2, 11, 7, 0x63],
            [15, 3, 2, 0],
        ] {
            let mut data = head.to_vec();
            data.extend_from_slice(src.as_bytes());
            // 既定の上限で通す（ファズの上限では、拡大する倍率の重い文書を見積もりが断って何も確かめない）
            let out = crate::fuzzing::render_ops_limited(
                &data,
                &crate::fuzzing::fuzz_resources(),
                &crate::limits::Limits::DEFAULT,
                &crate::limits::RenderLimits::DEFAULT,
            );
            assert_eq!(out.check, crate::fuzzing::Check::Ok, "{head:?} {src}");
            // 断らずに描く所まで届く（中身を読まない filter は塗る項目を持たないので、描いた画素で見る）
            assert!(out.drew, "{head:?} {src}");
        }
    }
}

/// pattern のタイルの中の feImage：タイルの行の置き場は、中身の項目の辺の数だけで取る（層の項目の `edges[1]` はプリミティブの
/// 番号か残した層の数で、辺の数ではない。領域が空になった feImage の番号は `u32::MAX`）。見積もりが通れば計画も通る
/// （D2。E2e の 2 回目のレビューの S4）。
fn tile_docs() -> Vec<(&'static str, String)> {
    let doc = |defs: &str, body: &str| {
        doc120(&format!(
            "<defs><rect id=\"t\" width=\"5\" height=\"5\" fill=\"red\"/>{defs}<pattern id=\"pt\" width=\"20\" height=\"20\" patternUnits=\"userSpaceOnUse\">{body}</pattern></defs>\
             <rect width=\"50\" height=\"30\" fill=\"url(#pt)\"/><rect x=\"60\" y=\"40\" width=\"30\" height=\"20\" fill=\"#06c\"/>"
        ))
    };
    let fe = "<filter id=\"f\"><feImage href=\"#t\"/></filter>";
    let long = |n: usize| {
        format!(
            "<filter id=\"f\">{}<feImage href=\"#t\"/></filter>",
            "<feFlood flood-color=\"#0a0\" x=\"0\" y=\"0\" width=\"1\" height=\"1\"/>".repeat(n)
        )
    };
    let far = "<rect x=\"2e7\" width=\"5\" height=\"5\" filter=\"url(#f)\"/>";
    let near = "<rect x=\"4\" y=\"4\" width=\"9\" height=\"9\" filter=\"url(#f)\"/>";
    vec![
        // filter の領域が ±2²² 画素の外で空になる（右・左・下・回した枠。縮める頭でも外）
        ("far-x", doc(fe, far)),
        ("far-left", doc(fe, "<rect x=\"-2e7\" width=\"5\" height=\"5\" filter=\"url(#f)\"/>")),
        ("far-y", doc(fe, "<rect y=\"2e7\" width=\"5\" height=\"5\" filter=\"url(#f)\"/>")),
        (
            "far-rotated",
            doc(fe, "<g transform=\"rotate(30)\"><rect x=\"9e6\" width=\"5\" height=\"5\" filter=\"url(#f)\"/></g>"),
        ),
        // 空の領域のものと、辺を持つ塗り・見える feImage が同じタイルに並ぶ
        ("far-and-near", doc(fe, &format!("<circle cx=\"10\" cy=\"10\" r=\"6\" fill=\"#fc0\"/>{far}{near}"))),
        // 入れ子の型紙と marker の中・clip-path と mask の中
        (
            "far-nested",
            doc(
                &format!(
                    "{fe}<pattern id=\"in\" width=\"6\" height=\"6\" patternUnits=\"userSpaceOnUse\">{far}</pattern>"
                ),
                "<rect width=\"15\" height=\"15\" fill=\"url(#in)\"/>",
            ),
        ),
        (
            "far-marker",
            doc(
                &format!(
                    "{fe}<marker id=\"mk\" markerWidth=\"9\" markerHeight=\"9\" overflow=\"visible\">{far}</marker>"
                ),
                "<path d=\"M2 2 L12 12\" stroke=\"#333\" marker-end=\"url(#mk)\"/>",
            ),
        ),
        (
            "far-clip-mask",
            doc(
                &format!(
                    "{fe}<clipPath id=\"c\"><rect width=\"9\" height=\"9\"/></clipPath><mask id=\"m\"><rect width=\"9\" height=\"9\" fill=\"#fff\"/>{far}</mask>"
                ),
                &format!(
                    "<g clip-path=\"url(#c)\" mask=\"url(#m)\"><rect width=\"12\" height=\"12\" fill=\"#c0c\"/>{far}</g>"
                ),
            ),
        ),
        // 領域は空でなく、番号（後ろのプリミティブ）か残した層の数が、塗りの辺の数より大きい
        ("late", doc(&long(200), near)),
        ("layers", doc(&format!("<filter id=\"f\">{}</filter>", "<feImage href=\"#t\"/>".repeat(40)), near)),
    ]
}

#[test]
fn feimage_in_tiles_takes_rows_for_edges_only() {
    let mut bad = Vec::new();
    for (name, src) in tile_docs() {
        for head in [[0u8, 0, 0, 0], [8, 0, 0, 0], [1, 37, 41, 0x35], [5, 9, 99, 0x77]] {
            let mut data = head.to_vec();
            data.extend_from_slice(src.as_bytes());
            let out = crate::fuzzing::render_ops_limited(
                &data,
                &crate::fuzzing::fuzz_resources(),
                &crate::limits::Limits::DEFAULT,
                &crate::limits::RenderLimits::DEFAULT,
            );
            if out.check != crate::fuzzing::Check::Ok || !out.drew {
                bad.push(format!("{name} {head:?} {:?} drew={}", out.check, out.drew));
            }
        }
    }
    // タイルの行の置き場の辺の数 ≤ 見積もりの辺の数（番号や層の数がまじると、置き場の余裕に隠れて上の確かめを通りうる）
    for (name, src) in tile_docs() {
        let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
        let t = d.build(&crate::fuzzing::fuzz_resources(), &Never).unwrap();
        let (_, _, tot) = t.estimate_with(&RenderOptions::DEFAULT, Quality::DEFAULT, &Never).unwrap();
        let plan = match t.plan(&RenderOptions::DEFAULT, &Never) {
            Ok(p) => p,
            Err(e) => {
                bad.push(format!("{name}：見積もりが通ったのに計画が {e:?}"));
                continue;
            }
        };
        let budget = crate::budget::Budget::new(crate::error::Stage::Plan, u64::MAX, u64::MAX, &Never);
        assert!(!plan.tiles.as_slice().is_empty(), "{name}");
        for tile in plan.tiles.as_slice() {
            let at = tile.items[0] as usize;
            let items = &plan.items.as_slice()[at..at + tile.items[1] as usize];
            let n = crate::render::max_item_edges(items, &budget).unwrap();
            if n > tot.max_item_edges {
                bad.push(format!("{name}：行の置き場の辺 {n} > 見積もり {}", tot.max_item_edges));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// 範囲の見積もり自身の払い（見積もりの段の手間）は、feImage の文書でも見積もりが `estimate_work` と比べる上限（`region_self`）の
/// 内（参照先の層の節をたどる分と、層を filter の終わりまで残す置き場の分も。E1c の 2 回目のレビューの軽微）。
#[test]
fn feimage_region_estimates_fit_their_own_bound() {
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
            PixelRect { x: 0, y: 0, width: w / 2, height: h },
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

/// data: の画像の feImage の画素 1 つの手間（[`crate::filter::RASTER_PIXEL`]）は、画像の塗りの 1 画素の 4 倍（filter の層は
/// 計画の層を使えないので数で持つ：ずれたらここで落ちる）。
#[test]
fn raster_pixel_work_follows_the_image_shader() {
    assert_eq!(crate::filter::RASTER_PIXEL, crate::plan::image::PIXEL * 4);
}
