//! filter の層（feFlood・feOffset・feMerge・feGaussianBlur と CSS の blur()。M4 の単位 D2）を、読む → 木 → 計画 → 描く の
//! 全体で確かめる：描く段までの確かめ（`fuzzing::render_ops`：形の約束・範囲の一致・同じ画素）と、決まった値。

use super::*;

/// 幅 `w`・高さ `h` の文書。
fn doc_sized(body: &str, w: u32, h: u32) -> String {
    format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\">{body}</svg>")
}

/// 100 × 100 の文書。
fn doc(body: &str) -> String {
    doc_sized(body, 100, 100)
}

/// 読んで木を作る。
fn tree(src: &str) -> Result<Tree, Error> {
    let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never)?;
    d.build(&crate::fuzzing::fuzz_resources(), &Never)
}

/// 公開の道で全体を描いた画素と幅。
fn render(src: &str) -> (Vec<u8>, u32) {
    let t = tree(src).unwrap();
    let plan = t.plan(&RenderOptions::DEFAULT, &Never).unwrap();
    let (w, h) = (plan.width, plan.height);
    let mut px = vec![0u8; (w * h * 4) as usize];
    plan.render(&mut PixmapMut::new(&mut px, w, h, (w * 4) as usize).unwrap(), &Never).unwrap();
    (px, w)
}

/// 画素 (x, y)。
fn at(img: &(Vec<u8>, u32), x: u32, y: u32) -> [u8; 4] {
    let i = ((y * img.1 + x) * 4) as usize;
    [img.0[i], img.0[i + 1], img.0[i + 2], img.0[i + 3]]
}

const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const CLEAR: [u8; 4] = [0; 4];

/// 描く段までの確かめを通す文書（描く木で filter を描く）。
fn docs() -> Vec<String> {
    let flood = "<filter id=\"fl\"><feFlood flood-color=\"#f00\"/></filter>";
    let off = "<filter id=\"o\" x=\"-1\" y=\"-1\" width=\"3\" height=\"3\"><feOffset dx=\"10\" dy=\"-5\"/></filter>";
    let blur =
        "<filter id=\"b\" x=\"-1\" y=\"-1\" width=\"3\" height=\"3\"><feGaussianBlur stdDeviation=\"3\"/></filter>";
    let merge = "<filter id=\"m\"><feFlood flood-color=\"#00f\" flood-opacity=\".5\" result=\"a\"/><feMerge><feMergeNode in=\"a\"/><feMergeNode in=\"SourceGraphic\"/></feMerge></filter>";
    let rect = "<rect x=\"40\" y=\"40\" width=\"20\" height=\"20\" fill=\"#08f\"";
    let mut v = vec![
        doc(&format!("{flood}{rect} filter=\"url(#fl)\"/>")),
        doc(&format!("{off}{rect} filter=\"url(#o)\"/>")),
        doc(&format!("{blur}{rect} filter=\"url(#b)\"/>")),
        doc(&format!("{merge}{rect} filter=\"url(#m)\"/>")),
        doc(&format!("{rect} style=\"filter: blur(2px)\"/>")),
        // 入れ子・1 つの要素に 2 つ・CSS の関数と url
        doc(&format!("{off}{blur}<g filter=\"url(#o)\">{rect} filter=\"url(#b)\"/></g>")),
        doc(&format!("{off}{blur}{rect} style=\"filter: url(#o) url(#b)\"/>")),
        doc(&format!("{off}{rect} style=\"filter: url(#o) blur(1.5px)\"/>")),
        // 中身のない filter・中身のない群（userSpaceOnUse の feFlood は描く）
        doc(&format!("<filter id=\"e\"/>{rect} filter=\"url(#e)\"/>")),
        doc(
            "<filter id=\"u\" filterUnits=\"userSpaceOnUse\" x=\"10\" y=\"10\" width=\"30\" height=\"30\"><feFlood flood-color=\"#00f\"/></filter><g filter=\"url(#u)\"/>",
        ),
        // clip・mask・不透明度と
        doc(&format!(
            "{flood}<clipPath id=\"c\"><rect width=\"50\" height=\"100\"/></clipPath><mask id=\"k\"><rect width=\"100\" height=\"55\" fill=\"#fff\"/></mask><g clip-path=\"url(#c)\" mask=\"url(#k)\" opacity=\".5\" filter=\"url(#fl)\">{rect}/></g>"
        )),
        // mask の中身の filter・filter の中身の clip
        doc(&format!(
            "<mask id=\"k\"><rect x=\"20\" y=\"20\" width=\"60\" height=\"60\" fill=\"#fff\" style=\"filter: blur(3px)\"/></mask><rect width=\"100\" height=\"100\" mask=\"url(#k)\"/>{off}<clipPath id=\"c\"><circle cx=\"50\" cy=\"50\" r=\"8\"/></clipPath><g filter=\"url(#o)\">{rect} clip-path=\"url(#c)\"/></g>"
        )),
        // linearRGB・objectBoundingBox の primitiveUnits・部分領域
        doc(
            "<filter id=\"l\" color-interpolation-filters=\"linearRGB\"><feGaussianBlur stdDeviation=\"2\"/></filter><g filter=\"url(#l)\"><rect x=\"30\" y=\"30\" width=\"20\" height=\"40\" fill=\"#f00\"/><rect x=\"50\" y=\"30\" width=\"20\" height=\"40\" fill=\"#0f0\"/></g>",
        ),
        doc(
            "<filter id=\"p\" primitiveUnits=\"objectBoundingBox\" x=\"-1\" y=\"-1\" width=\"3\" height=\"3\"><feOffset dx=\".5\"/><feGaussianBlur stdDeviation=\".1 0\"/></filter><rect x=\"20\" y=\"20\" width=\"20\" height=\"20\" filter=\"url(#p)\"/>",
        ),
        doc(
            "<filter id=\"s\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"100\" height=\"100\"><feFlood x=\"10\" y=\"20\" width=\"5\" height=\"5\" flood-color=\"#0f0\" result=\"a\"/><feOffset in=\"a\" dx=\"3\" y=\"0\" height=\"22\"/><feMerge x=\"5\"><feMergeNode/><feMergeNode in=\"SourceAlpha\"/></feMerge></filter><rect x=\"30\" y=\"30\" width=\"9\" height=\"9\" fill=\"#f0f\" filter=\"url(#s)\"/>",
        ),
        // 大きなぼかし（σ の頭打ちも）・キャンバスの外の中身・変形
        doc(&format!(
            "<filter id=\"L\" filterUnits=\"userSpaceOnUse\" x=\"-500\" y=\"-500\" width=\"1100\" height=\"1100\"><feGaussianBlur stdDeviation=\"500 3\"/></filter>{rect} filter=\"url(#L)\"/><rect width=\"9\" height=\"9\" style=\"filter: blur(10000px)\"/>"
        )),
        doc(&format!(
            "{off}{blur}<rect x=\"-30\" y=\"20\" width=\"25\" height=\"20\" filter=\"url(#o)\"/><rect x=\"-20\" y=\"60\" width=\"25\" height=\"20\" filter=\"url(#b)\"/>"
        )),
        doc(&format!(
            "{off}{blur}<g transform=\"translate(10 5) scale(2 -1.5) translate(0 -80)\"><rect width=\"20\" height=\"20\" filter=\"url(#o)\"/><rect x=\"20\" width=\"10\" height=\"10\" filter=\"url(#b)\"/></g>"
        )),
        // 線と模様の塗り・画像の中身
        doc(&format!(
            "{blur}<pattern id=\"pt\" width=\"4\" height=\"4\" patternUnits=\"userSpaceOnUse\"><rect width=\"2\" height=\"2\"/></pattern><circle cx=\"50\" cy=\"50\" r=\"20\" fill=\"url(#pt)\" stroke=\"#f00\" stroke-width=\"3\" filter=\"url(#b)\"/>"
        )),
    ];
    // 源は filter の領域で切らない：ぼかしは領域の外の帯を読み、feOffset は領域の外の中身を運び込む
    v.push(doc(
        "<filter id=\"r\" filterUnits=\"userSpaceOnUse\" x=\"30\" y=\"30\" width=\"40\" height=\"40\"><feGaussianBlur stdDeviation=\"3\"/></filter><g filter=\"url(#r)\"><rect x=\"10\" y=\"10\" width=\"80\" height=\"80\" fill=\"#2e8b57\"/><rect x=\"24\" y=\"10\" width=\"5\" height=\"80\" fill=\"#f00\"/></g>",
    ));
    v.push(doc(
        "<filter id=\"q\" filterUnits=\"userSpaceOnUse\" x=\"20\" y=\"20\" width=\"50\" height=\"50\"><feOffset dx=\"-25\" result=\"a\"/><feOffset in=\"SourceAlpha\" dy=\"-40\" result=\"b\"/><feMerge><feMergeNode in=\"a\"/><feMergeNode in=\"b\"/></feMerge></filter><g filter=\"url(#q)\"><rect x=\"75\" y=\"30\" width=\"10\" height=\"20\" fill=\"#f00\"/><rect x=\"30\" y=\"75\" width=\"20\" height=\"10\" fill=\"#00f\"/></g>",
    ));
    // 据える clip（外の群の clip だけ）の下の filter の群
    v.push(doc(&format!(
        "{blur}<clipPath id=\"sc\"><rect x=\"25\" y=\"25\" width=\"50\" height=\"45\"/></clipPath><g clip-path=\"url(#sc)\"><g filter=\"url(#b)\">{rect}/><circle cx=\"30\" cy=\"65\" r=\"9\" fill=\"#f0f\"/></g><rect x=\"60\" y=\"60\" width=\"30\" height=\"30\" fill=\"#0a0\"/></g>"
    )));
    // 入れ子の filter で、内の中身の要る範囲が外の要る範囲より広い（内の大きなずらしと大きなぼかし）
    v.push(doc(&format!(
        "{blur}<filter id=\"O\" filterUnits=\"userSpaceOnUse\" x=\"-50\" y=\"-50\" width=\"200\" height=\"200\"><feOffset dx=\"45\" dy=\"-30\" result=\"a\"/><feGaussianBlur in=\"a\" stdDeviation=\"6 1\"/></filter><g filter=\"url(#b)\"><g filter=\"url(#O)\"><rect x=\"-10\" y=\"60\" width=\"30\" height=\"30\" fill=\"#f80\"/><rect x=\"5\" y=\"5\" width=\"6\" height=\"80\" fill=\"#08f\"/></g></g>"
    )));
    // プリミティブのない filter の深い入れ子（計画の一時の置き場：空けた区画と積み上げ）
    let mut deep = String::from("<filter id=\"e\"/>");
    for _ in 0..200 {
        deep.push_str("<g filter=\"url(#e)\">");
    }
    deep.push_str("<rect width=\"9\" height=\"9\"/>");
    for _ in 0..200 {
        deep.push_str("</g>");
    }
    v.push(doc(&deep));
    // 大きなキャンバス（範囲を広げた範囲と照らす）
    v.push(doc_sized(
        &format!("{blur}{off}<g filter=\"url(#b)\"><rect x=\"100\" y=\"100\" width=\"300\" height=\"200\" fill=\"#08f\" filter=\"url(#o)\"/></g>"),
        600,
        500,
    ));
    v
}

/// どの文書も木を作れて（filter を断らない）、描く段までの確かめを通る。
#[test]
fn filter_documents_pass_the_render_checks() {
    for src in docs() {
        tree(&src).unwrap_or_else(|e| panic!("{e:?} {src}"));
        for head in
            [[0u8, 0, 0, 0], [8, 0, 0, 0], [1, 37, 41, 0x35], [3, 200, 10, 0xf2], [8, 128, 128, 0x33], [5, 9, 99, 0x77]]
        {
            let mut data = head.to_vec();
            data.extend_from_slice(src.as_bytes());
            let out = crate::fuzzing::render_ops(&data);
            assert_eq!(out.check, crate::fuzzing::Check::Ok, "{head:?} {src}");
        }
    }
}

/// feFlood は filter の領域（既定は外接矩形の −10%・120%）を塗り、中身を描かない。
#[test]
fn flood_fills_the_filter_region() {
    let img = render(&doc(
        "<filter id=\"f\"><feFlood flood-color=\"#f00\"/></filter><rect x=\"40\" y=\"40\" width=\"20\" height=\"20\" fill=\"#00f\" filter=\"url(#f)\"/>",
    ));
    for (x, y, want) in [(38, 38, RED), (61, 61, RED), (50, 50, RED), (37, 50, CLEAR), (62, 50, CLEAR), (50, 62, CLEAR)]
    {
        assert_eq!(at(&img, x, y), want, "({x}, {y})");
    }
    // 部分領域（ユーザー単位）
    let img = render(&doc(
        "<filter id=\"s\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"100\" height=\"100\"><feFlood x=\"10\" y=\"20\" width=\"5\" height=\"5\" flood-color=\"#0f0\"/></filter><rect width=\"1\" height=\"1\" filter=\"url(#s)\"/>",
    ));
    for (x, y, want) in
        [(10, 20, GREEN), (14, 24, GREEN), (15, 22, CLEAR), (9, 22, CLEAR), (12, 25, CLEAR), (0, 0, CLEAR)]
    {
        assert_eq!(at(&img, x, y), want, "({x}, {y})");
    }
}

/// feOffset は整数の画素だけずらし、filter の領域で切る。objectBoundingBox の primitiveUnits は外接矩形の幅を掛ける。
/// キャンバスの外の中身もずらして描く。
#[test]
fn offsets_move_the_content() {
    let o = "<filter id=\"o\" x=\"-1\" y=\"-1\" width=\"3\" height=\"3\"><feOffset dx=\"10\" dy=\"-5\"/></filter>";
    let img = render(&doc(&format!(
        "{o}<rect x=\"20\" y=\"30\" width=\"10\" height=\"10\" fill=\"#0f0\" filter=\"url(#o)\"/>"
    )));
    for (x, y, want) in [(30, 25, GREEN), (39, 34, GREEN), (29, 30, CLEAR), (35, 35, CLEAR), (25, 32, CLEAR)] {
        assert_eq!(at(&img, x, y), want, "({x}, {y})");
    }
    // 既定の領域（±10%）で切る
    let img = render(&doc(
        "<filter id=\"c\"><feOffset dx=\"15\"/></filter><rect x=\"20\" y=\"20\" width=\"20\" height=\"20\" fill=\"#00f\" filter=\"url(#c)\"/>",
    ));
    for (x, y, want) in [(35, 30, BLUE), (41, 30, BLUE), (42, 30, CLEAR), (34, 30, CLEAR)] {
        assert_eq!(at(&img, x, y), want, "({x}, {y})");
    }
    let img = render(&doc(
        "<filter id=\"p\" primitiveUnits=\"objectBoundingBox\" x=\"-1\" y=\"-1\" width=\"3\" height=\"3\"><feOffset dx=\".5\"/></filter><rect x=\"20\" y=\"20\" width=\"20\" height=\"20\" fill=\"#f00\" filter=\"url(#p)\"/>",
    ));
    for (x, y, want) in [(30, 30, RED), (49, 39, RED), (29, 30, CLEAR), (50, 30, CLEAR)] {
        assert_eq!(at(&img, x, y), want, "({x}, {y})");
    }
    let img = render(&doc(&format!(
        "{o}<rect x=\"-30\" y=\"40\" width=\"25\" height=\"20\" fill=\"#f00\" filter=\"url(#o)\"/>"
    )));
    for (x, y, want) in [(0, 40, RED), (4, 54, RED), (5, 40, CLEAR), (2, 55, CLEAR)] {
        assert_eq!(at(&img, x, y), want, "({x}, {y})");
    }
    // 源は filter の領域で切らない（Chrome と同じ）：領域の外の中身を運び込み、結果は領域で切る
    let img = render(&doc(
        "<filter id=\"q\" filterUnits=\"userSpaceOnUse\" x=\"20\" y=\"20\" width=\"40\" height=\"40\"><feOffset dx=\"-25\"/></filter><g filter=\"url(#q)\"><rect x=\"75\" y=\"30\" width=\"10\" height=\"20\" fill=\"#f00\"/><rect x=\"30\" y=\"30\" width=\"10\" height=\"10\" fill=\"#00f\"/></g>",
    ));
    for (x, y, want) in
        [(50, 30, RED), (59, 49, RED), (49, 40, CLEAR), (60, 40, CLEAR), (35, 35, CLEAR), (5, 35, CLEAR)]
    {
        assert_eq!(at(&img, x, y), want, "({x}, {y})");
    }
}

/// ぼかしは左右・上下に対称で、キャンバスの外の中身も整数のずらしと同じに数える。
#[test]
fn blurs_are_symmetric_and_see_outside_the_canvas() {
    let b = "<filter id=\"b\" x=\"-1\" y=\"-1\" width=\"3\" height=\"3\"><feGaussianBlur stdDeviation=\"3\"/></filter>";
    let img = render(&doc(&format!("{b}<rect x=\"40\" y=\"40\" width=\"20\" height=\"20\" filter=\"url(#b)\"/>")));
    for y in 25..75 {
        for x in 25..75 {
            let p = at(&img, x, y);
            assert_eq!(p, at(&img, 99 - x, y), "({x}, {y})");
            assert_eq!(p, at(&img, x, 99 - y), "({x}, {y})");
            // x の段を 8 ビットに丸めてから y の段を求めるので、縦横の入れ替えは丸めの 1 だけずれうる
            assert!(p[3].abs_diff(at(&img, y, x)[3]) <= 1, "({x}, {y})");
        }
    }
    assert_eq!(at(&img, 50, 50), [0, 0, 0, 255]);
    let edge = at(&img, 38, 50)[3];
    assert!(edge > 0 && edge < 255, "{edge}");
    assert_eq!(at(&img, 20, 50), CLEAR);
    // CSS の blur()：キャンバスの左の辺の外の中身
    let left =
        render(&doc("<rect x=\"-20\" y=\"30\" width=\"25\" height=\"40\" fill=\"#f80\" style=\"filter: blur(2px)\"/>"));
    let moved = render(&doc_sized(
        "<g transform=\"translate(50 0)\"><rect x=\"-20\" y=\"30\" width=\"25\" height=\"40\" fill=\"#f80\" style=\"filter: blur(2px)\"/></g>",
        150,
        100,
    ));
    for y in 20..80 {
        for x in 0..15 {
            assert_eq!(at(&left, x, y), at(&moved, x + 50, y), "({x}, {y})");
        }
    }
    assert!(at(&left, 7, 50)[3] > 0 && at(&left, 7, 50)[3] < 255);
    // 源は filter の領域で切らない（Chrome と同じ）：領域が一様な中身を切る縁は硬く、領域のすぐ外の赤い帯がにじむ
    let img = render(&doc(
        "<filter id=\"r\" filterUnits=\"userSpaceOnUse\" x=\"30\" y=\"30\" width=\"40\" height=\"40\"><feGaussianBlur stdDeviation=\"3\"/></filter><g filter=\"url(#r)\"><rect x=\"10\" y=\"10\" width=\"80\" height=\"80\" fill=\"#00f\"/><rect x=\"24\" y=\"10\" width=\"5\" height=\"80\" fill=\"#f00\"/></g>",
    ));
    assert_eq!(at(&img, 69, 50), BLUE);
    assert_eq!(at(&img, 50, 30), BLUE);
    assert_eq!(at(&img, 70, 50), CLEAR);
    assert_eq!(at(&img, 50, 29), CLEAR);
    let p = at(&img, 30, 50);
    assert!(p[0] > 0 && p[3] == 255, "{p:?}");
    assert_eq!(at(&img, 45, 50), BLUE);
}

/// feMerge は前の入力の上に重ねる（2 つ目からは乗算済みの f64 で重ね、1 度だけ丸める）。
#[test]
fn merges_stack_the_inputs() {
    let img = render(&doc(
        "<filter id=\"m\"><feFlood flood-color=\"#00f\" flood-opacity=\".5\" result=\"a\"/><feMerge><feMergeNode in=\"a\"/><feMergeNode in=\"SourceGraphic\"/></feMerge></filter><rect x=\"40\" y=\"40\" width=\"20\" height=\"20\" fill=\"#f00\" filter=\"url(#m)\"/>",
    ));
    assert_eq!(at(&img, 50, 50), RED);
    assert_eq!(at(&img, 39, 39), [0, 0, 128, 128]);
    assert_eq!(at(&img, 37, 50), CLEAR);
    // 半透明の中身を決まった色の上に（sRGB）：乗算済みで (127.5, 0, 0, 127.5) + (0, 0, 127.5, 127.5)·0.5
    let half = |space: &str| {
        render(&doc(&format!(
            "<filter id=\"m\" color-interpolation-filters=\"{space}\"><feFlood flood-color=\"#00f\" flood-opacity=\".5\" result=\"a\"/><feMerge><feMergeNode in=\"a\"/><feMergeNode in=\"SourceGraphic\"/></feMerge></filter><rect x=\"40\" y=\"40\" width=\"20\" height=\"20\" fill=\"#f00\" fill-opacity=\".5\" filter=\"url(#m)\"/>"
        )))
    };
    let p = at(&half("sRGB"), 50, 50);
    assert!(p[0].abs_diff(128) <= 1 && p[1] == 0 && p[2].abs_diff(64) <= 1 && p[3].abs_diff(192) <= 1, "{p:?}");
    // 既定の linearRGB：線形の空間で重ねた (128, 0, 64, 192) を sRGB に戻す（r = 2/3、b = 1/3 の線形の値）
    let p = at(&half("linearRGB"), 50, 50);
    assert!(p[0].abs_diff(161) <= 1 && p[1] == 0 && p[2].abs_diff(118) <= 1 && p[3].abs_diff(192) <= 1, "{p:?}");
}

/// 1 つの要素の filter の並びは前から順に掛かり、入れ子の群と同じ画素になる。中身のない filter は何も描かない。
#[test]
fn filter_lists_and_nesting() {
    let o = "<filter id=\"o\" x=\"-1\" y=\"-1\" width=\"3\" height=\"3\"><feOffset dx=\"10\" dy=\"-5\"/></filter>";
    let rect = "<rect x=\"40\" y=\"40\" width=\"20\" height=\"20\" fill=\"#08f\"";
    let list = render(&doc(&format!("{o}{rect} style=\"filter: url(#o) blur(1.5px)\"/>")));
    let nested = render(&doc(&format!("{o}<g style=\"filter: blur(1.5px)\">{rect} filter=\"url(#o)\"/></g>")));
    assert_eq!(list, nested);
    assert_eq!(at(&list, 60, 45)[3], 255);
    assert_eq!(at(&list, 45, 45)[3], 0);
    // 中身のない filter
    let img = render(&doc(&format!(
        "<rect width=\"100\" height=\"100\" fill=\"#0f0\"/><filter id=\"e\"/>{rect} filter=\"url(#e)\"/>"
    )));
    assert_eq!(at(&img, 50, 50), GREEN);
    // 中身のない群の userSpaceOnUse の feFlood
    let img = render(&doc(
        "<filter id=\"u\" filterUnits=\"userSpaceOnUse\" x=\"10\" y=\"10\" width=\"30\" height=\"30\"><feFlood flood-color=\"#00f\"/></filter><g filter=\"url(#u)\"/>",
    ));
    assert_eq!(at(&img, 20, 20), BLUE);
    assert_eq!(at(&img, 5, 5), CLEAR);
}

/// filter のあとに clip・mask・不透明度が掛かる。
#[test]
fn filters_come_before_clip_mask_and_opacity() {
    let img = render(&doc(
        "<filter id=\"fl\"><feFlood flood-color=\"#f00\"/></filter><clipPath id=\"c\"><rect width=\"50\" height=\"100\"/></clipPath><mask id=\"k\"><rect width=\"100\" height=\"55\" fill=\"#fff\"/></mask><g clip-path=\"url(#c)\" mask=\"url(#k)\" opacity=\".5\" filter=\"url(#fl)\"><rect x=\"40\" y=\"40\" width=\"20\" height=\"20\"/></g>",
    ));
    let p = at(&img, 45, 45);
    assert!(p[3].abs_diff(128) <= 1 && p[0] == p[3] && p[1] == 0 && p[2] == 0, "{p:?}");
    assert_eq!(at(&img, 39, 39)[3], p[3]);
    assert_eq!(at(&img, 55, 45), CLEAR);
    assert_eq!(at(&img, 45, 56), CLEAR);
}

/// linearRGB のぼかしは赤と緑の境で sRGB より明るい。
#[test]
fn linear_rgb_mixes_brighter() {
    let body = |space: &str| {
        doc(&format!(
            "<filter id=\"l\" color-interpolation-filters=\"{space}\"><feGaussianBlur stdDeviation=\"2\"/></filter><g filter=\"url(#l)\"><rect x=\"30\" y=\"30\" width=\"20\" height=\"40\" fill=\"#f00\"/><rect x=\"50\" y=\"30\" width=\"20\" height=\"40\" fill=\"#0f0\"/></g>"
        ))
    };
    let (lin, srgb) = (render(&body("linearRGB")), render(&body("sRGB")));
    let (a, b) = (at(&lin, 50, 50), at(&srgb, 50, 50));
    assert_eq!((a[3], b[3]), (255, 255));
    assert!(a[0] > b[0] + 30 && a[1] > b[1] + 30, "{a:?} {b:?}");
    // 境から遠い所は同じ
    assert_eq!(at(&lin, 35, 50), at(&srgb, 35, 50));
}

/// 軸に平行でない変形の filter はまだ描かない（局所の面は D2b）。
#[test]
fn rotated_filters_are_not_yet() {
    let o = "<filter id=\"o\"><feOffset dx=\"3\"/></filter>";
    let e =
        tree(&doc(&format!("{o}<g transform=\"rotate(30)\"><rect width=\"9\" height=\"9\" filter=\"url(#o)\"/></g>")));
    assert!(
        matches!(&e, Err(Error::Unsupported(u)) if u.feature == crate::error::Feature::NotYet(crate::error::Later::Filter)),
        "{:?}",
        e.err()
    );
    // 90° の回転・裏返しは軸に平行（b・c が 0 でない）なのでまだ描かない。拡大と裏返しの拡大は描く
    assert!(
        tree(&doc(&format!("{o}<rect width=\"9\" height=\"9\" transform=\"rotate(90)\" filter=\"url(#o)\"/>")))
            .is_err()
    );
    assert!(
        tree(&doc(&format!("{o}<rect width=\"9\" height=\"9\" transform=\"scale(-2 3)\" filter=\"url(#o)\"/>")))
            .is_ok()
    );
}

/// 範囲の見積もり自身の払い（見積もりの段の手間）は、見積もりが `estimate_work` と比べる上限（`region_self`）の内（filter の置き場を
/// 取る分と、中身の要る範囲を積む分も。D2a の 1 回目のレビューの中）。
#[test]
fn region_estimates_fit_their_own_bound() {
    let open = RenderOptions {
        limits: RenderLimits { estimate_work: u64::MAX, ..RenderLimits::DEFAULT },
        ..RenderOptions::DEFAULT
    };
    for (k, src) in docs().iter().enumerate() {
        let t = tree(src).unwrap();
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
