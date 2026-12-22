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

/// 試しの画像（ファズのデコーダの形：幅 5・高さ 4 と、くり返す RGBA8 の画素）の data: の URL。
const IMG: &str = "data:image/x-sumie-fuzz;base64,BQQAyCge/wrcHsgAAFp4+vr6/w==";

/// 領域が利用者の原点から始まる feFlood（局所の面の中の同じ変形の入れ子。D2b1 の 2 回目のレビュー）。
const ORIGIN: &str = "<filter id=\"a\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"40\" height=\"40\"><feFlood flood-color=\"#f00\"/></filter>";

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
    // 局所の面（回転・斜め・一様でない拡大。M4 の単位 D2b）：ずらし・x と y で違うぼかし・部分領域・入れ子・中身の mask と
    // 据える clip と clip・marker・模様・細い線と non-scaling-stroke・描かない変形
    v.push(doc(&format!(
        "{off}<g transform=\"translate(60 20) rotate(30)\"><rect width=\"40\" height=\"30\" fill=\"#08f\" filter=\"url(#o)\"/></g>"
    )));
    v.push(doc(
        "<filter id=\"bx\" x=\"-1\" y=\"-1\" width=\"3\" height=\"3\"><feGaussianBlur stdDeviation=\"6 1\"/></filter><g transform=\"translate(60 20) rotate(45)\"><rect width=\"40\" height=\"30\" fill=\"#08f\" filter=\"url(#bx)\"/></g>",
    ));
    v.push(doc(&format!(
        "{blur}<g transform=\"translate(20 30) skewX(30)\"><rect width=\"40\" height=\"40\" fill=\"#2a2\" filter=\"url(#b)\"/></g><g transform=\"translate(30 60) scale(1 .5) rotate(25)\"><rect width=\"50\" height=\"40\" fill=\"#963\" filter=\"url(#o)\"/></g>"
    )));
    v.push(doc(
        "<filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"60\" height=\"60\"><feFlood x=\"10\" y=\"5\" width=\"30\" height=\"20\" flood-color=\"#c0f\" flood-opacity=\".7\" result=\"a\"/><feMerge><feMergeNode in=\"a\"/><feMergeNode in=\"SourceAlpha\"/></feMerge></filter><g transform=\"translate(40 10) rotate(20)\"><rect width=\"50\" height=\"50\" fill=\"#0a0\" filter=\"url(#f)\"/></g>",
    ));
    v.push(doc(&format!(
        "{blur}{off}<g transform=\"translate(50 20) rotate(30)\" filter=\"url(#b)\"><g transform=\"rotate(25)\"><rect width=\"30\" height=\"25\" fill=\"#06c\" filter=\"url(#o)\"/></g><rect x=\"10\" y=\"30\" width=\"10\" height=\"10\" fill=\"#f00\" filter=\"url(#o)\"/></g>"
    )));
    v.push(doc(&format!(
        "{blur}<mask id=\"k\"><rect width=\"20\" height=\"40\" fill=\"#fff\"/></mask><clipPath id=\"c\"><circle cx=\"25\" cy=\"20\" r=\"14\"/></clipPath><clipPath id=\"sc\"><rect x=\"5\" y=\"5\" width=\"30\" height=\"30\"/></clipPath><g transform=\"translate(55 15) rotate(35)\" filter=\"url(#b)\"><rect width=\"40\" height=\"40\" fill=\"#09f\" mask=\"url(#k)\"/><g clip-path=\"url(#c)\"><rect width=\"50\" height=\"40\" fill=\"#f30\"/></g><g clip-path=\"url(#sc)\"><rect width=\"20\" height=\"50\" fill=\"#0f0\" opacity=\".5\"/><rect x=\"15\" width=\"20\" height=\"50\" fill=\"#00f\" opacity=\".5\"/></g></g>"
    )));
    v.push(doc(&format!(
        "{blur}<marker id=\"mk\" markerWidth=\"6\" markerHeight=\"6\" refX=\"3\" refY=\"3\"><circle cx=\"3\" cy=\"3\" r=\"3\" fill=\"#f0f\"/></marker><pattern id=\"pt\" width=\"4\" height=\"4\" patternUnits=\"userSpaceOnUse\"><rect width=\"2\" height=\"2\"/></pattern><g transform=\"translate(20 60) rotate(-30)\" filter=\"url(#b)\"><path d=\"M0 0 L60 0\" stroke=\"#000\" stroke-width=\"0.5\" marker-end=\"url(#mk)\"/><path d=\"M0 10 L60 10\" stroke=\"#00f\" stroke-width=\"3\" vector-effect=\"non-scaling-stroke\"/><rect y=\"15\" width=\"30\" height=\"12\" fill=\"url(#pt)\"/></g>"
    )));
    v.push(doc(&format!(
        "{blur}<g transform=\"matrix(1 1 1 1 10 10)\"><rect width=\"30\" height=\"30\" fill=\"#f00\" filter=\"url(#b)\"/></g><g transform=\"rotate(30) scale(1e-30)\"><rect width=\"30\" height=\"30\" filter=\"url(#b)\"/></g>"
    )));
    // 局所の面の 1 回目のレビュー（D2b1）：頭打ちの枝（skewX(80°)・skewX(89°)）、写した点が有限でない極端な斜め、利用者の
    // 座標が大きい回した要素、回した CSS の関数（領域が幾何の箱）、mask の写しの中・外の据える clip の下の回した filter、回した
    // 要素の filter の並び
    v.push(doc(&format!(
        "{blur}<g transform=\"translate(10 20) skewX(80)\"><rect width=\"8\" height=\"30\" fill=\"#2a2\" filter=\"url(#b)\"/></g><g transform=\"translate(60 40) skewX(89)\"><rect width=\"4\" height=\"0.5\" fill=\"#a22\" filter=\"url(#b)\"/></g>"
    )));
    v.push(doc(
        "<filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"50\" height=\"50\"><feFlood flood-color=\"#f00\"/></filter><g transform=\"matrix(1 0 1e307 1 0 0)\"><rect width=\"10\" height=\"10\" filter=\"url(#f)\"/></g><g transform=\"matrix(1e308 0 -1e308 1 0 0)\"><rect width=\"10\" height=\"10\" filter=\"url(#f)\"/></g>",
    ));
    v.push(doc(&format!(
        "{blur}<g transform=\"rotate(10) translate(-5000000 0)\"><rect x=\"5000000\" y=\"20\" width=\"40\" height=\"30\" fill=\"#08f\" filter=\"url(#b)\"/></g>"
    )));
    v.push(doc(
        "<g transform=\"rotate(30 50 50)\"><rect x=\"30\" y=\"35\" width=\"40\" height=\"30\" fill=\"#08f\" style=\"filter: blur(2px)\"/></g>",
    ));
    v.push(doc(&format!(
        "{blur}<mask id=\"mm\"><g transform=\"rotate(30 50 50)\" filter=\"url(#b)\"><rect x=\"30\" y=\"30\" width=\"40\" height=\"40\" fill=\"#fff\"/></g></mask><rect width=\"100\" height=\"100\" fill=\"#08f\" mask=\"url(#mm)\"/>"
    )));
    v.push(doc(&format!(
        "{blur}<clipPath id=\"sc2\"><rect x=\"25\" y=\"25\" width=\"50\" height=\"45\"/></clipPath><g clip-path=\"url(#sc2)\"><g transform=\"rotate(30 50 50)\" filter=\"url(#b)\"><rect x=\"30\" y=\"30\" width=\"40\" height=\"40\" fill=\"#f80\"/></g></g>"
    )));
    v.push(doc(&format!(
        "{off}{blur}<g transform=\"rotate(30 50 50) scale(1.7)\"><rect x=\"20\" y=\"20\" width=\"20\" height=\"15\" fill=\"#08f\" style=\"filter: url(#o) url(#b)\"/><rect x=\"10\" y=\"40\" width=\"10\" height=\"10\" fill=\"#0a0\" style=\"filter: url(#o) blur(1px)\"/></g>"
    )));
    // 局所の面の 2 回目のレビュー（D2b1）：斜め・回したあとの一様でない拡大の下の non-scaling の太い線と細い線、格子の
    // filter の中の回した filter、局所の面の中の画像、同じ変形の入れ子と CSS の並び（領域が利用者の原点から始まる）
    v.push(doc(&format!(
        "{blur}<g transform=\"translate(20 20) skewX(30)\" filter=\"url(#b)\"><path d=\"M0 10H60M10 0V60M0 0L50 50\" fill=\"none\" stroke=\"#000\" stroke-width=\"4\" stroke-dasharray=\"7 3\" vector-effect=\"non-scaling-stroke\"/></g><g transform=\"translate(30 60) scale(1 .5) rotate(25)\" filter=\"url(#b)\"><path d=\"M0 0H50V20\" fill=\"none\" stroke=\"#00f\" stroke-width=\"3\" stroke-linejoin=\"round\" vector-effect=\"non-scaling-stroke\"/><path d=\"M0 30H50\" stroke=\"#f00\" stroke-width=\"0.6\" vector-effect=\"non-scaling-stroke\"/></g>"
    )));
    v.push(doc(&format!(
        "{blur}{off}<g filter=\"url(#b)\"><g transform=\"rotate(30 50 50)\" filter=\"url(#o)\"><rect x=\"30\" y=\"30\" width=\"40\" height=\"30\" fill=\"#08f\"/></g></g>"
    )));
    v.push(doc(&format!(
        "{blur}<g transform=\"rotate(20 50 50)\" filter=\"url(#b)\"><image href=\"{IMG}\" x=\"20\" y=\"25\" width=\"60\" height=\"45\" preserveAspectRatio=\"none\"/><image href=\"{IMG}\" x=\"10\" y=\"10\" width=\"20\" height=\"15\" style=\"image-rendering:pixelated\" transform=\"translate(3 4)\"/></g>"
    )));
    v.push(doc(&format!(
        "{blur}{ORIGIN}<g transform=\"rotate(3 50 50)\" filter=\"url(#b)\"><g filter=\"url(#a)\"><rect width=\"10\" height=\"10\"/></g></g><g transform=\"rotate(35 50 50)\"><rect width=\"10\" height=\"10\" style=\"filter: url(#a) url(#b)\"/></g>"
    )));
    // 局所の面の 3 回目のレビュー（D2b1）：回転の列の長さの丸めの残りと整数の領域の縁、直交でない面の中の translate の子の
    // filter、面の中の non-scaling の細い線（回転・斜め）、linearRGB の feMerge の縁
    v.push(doc(
        "<filter id=\"r\" filterUnits=\"userSpaceOnUse\" x=\"30\" y=\"30\" width=\"40\" height=\"40\"><feFlood flood-color=\"#f00\"/></filter><filter id=\"m\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"100\" height=\"100\"><feFlood flood-color=\"#fff\" x=\"20\" y=\"20\" width=\"25\" height=\"50\" result=\"w\"/><feMerge><feMergeNode in=\"SourceGraphic\"/><feMergeNode in=\"w\"/></feMerge></filter><g transform=\"rotate(3 50 50)\"><rect x=\"35\" y=\"35\" width=\"30\" height=\"30\" filter=\"url(#r)\"/></g><g transform=\"rotate(17 50 50)\" filter=\"url(#m)\"><rect x=\"10\" y=\"10\" width=\"60\" height=\"70\" fill=\"#000\"/></g>",
    ));
    v.push(doc(&format!(
        "{blur}{ORIGIN}<g transform=\"rotate(17 50 50) scale(1.3 .7)\" filter=\"url(#b)\"><g transform=\"translate(10.3 10.3)\" filter=\"url(#a)\"><rect width=\"5\" height=\"5\"/></g></g><g transform=\"translate(25 10) rotate(17)\" filter=\"url(#b)\"><path d=\"M0 10H70M10 0V70M0 0L60 60\" fill=\"none\" stroke=\"#000\" stroke-width=\"0.6\" stroke-dasharray=\"5 2\" vector-effect=\"non-scaling-stroke\"/></g><g transform=\"translate(20 40) skewX(60) scale(1 .5)\" filter=\"url(#b)\"><path d=\"M0 10H50M5 40 L50 30\" fill=\"none\" stroke=\"#00f\" stroke-width=\"0.6\" vector-effect=\"non-scaling-stroke\"/></g>"
    )));
    // pattern のタイルと marker の中身の filter（M4 の単位 D2b2）：窓が格子の端をまたぐタイル・回した pattern・タイルの中の
    // 回した filter・入れ子のタイル、向きのある marker の中身・marker の要素自身の filter・回した filter の群の中の marker・
    // 入れ子の marker・marker の中の pattern
    v.push(doc(&format!(
        "{blur}{off}<pattern id=\"pw\" x=\"13\" y=\"7\" width=\"45\" height=\"45\" patternUnits=\"userSpaceOnUse\"><rect width=\"20\" height=\"20\" fill=\"#930\" filter=\"url(#b)\"/><rect x=\"25\" y=\"25\" width=\"15\" height=\"15\" fill=\"#039\" filter=\"url(#o)\"/></pattern><pattern id=\"pr\" width=\"30\" height=\"30\" patternUnits=\"userSpaceOnUse\" patternTransform=\"rotate(30) scale(1.2 .8)\"><g transform=\"rotate(20 15 15)\" filter=\"url(#b)\"><rect x=\"8\" y=\"8\" width=\"14\" height=\"14\" fill=\"#0a0\"/></g></pattern><rect x=\"5\" y=\"5\" width=\"90\" height=\"45\" fill=\"url(#pw)\"/><rect x=\"5\" y=\"55\" width=\"90\" height=\"40\" fill=\"url(#pr)\" stroke=\"url(#pw)\" stroke-width=\"4\"/>"
    )));
    v.push(doc(&format!(
        "{blur}<pattern id=\"pi\" width=\"8\" height=\"8\" patternUnits=\"userSpaceOnUse\"><circle cx=\"4\" cy=\"4\" r=\"2\" fill=\"#f0f\" style=\"filter: blur(.7px)\"/></pattern><pattern id=\"po\" width=\"40\" height=\"40\" patternUnits=\"userSpaceOnUse\"><g filter=\"url(#b)\"><rect x=\"5\" y=\"5\" width=\"25\" height=\"25\" fill=\"url(#pi)\"/></g></pattern><rect width=\"100\" height=\"100\" fill=\"url(#po)\"/>"
    )));
    v.push(doc(&format!(
        "{blur}{off}<marker id=\"ma\" markerWidth=\"12\" markerHeight=\"12\" refX=\"6\" refY=\"6\" orient=\"auto\" markerUnits=\"userSpaceOnUse\" overflow=\"visible\"><path d=\"M0 0 L12 6 L0 12z\" fill=\"#c30\" filter=\"url(#o)\"/></marker><marker id=\"me\" markerWidth=\"16\" markerHeight=\"16\" refX=\"8\" refY=\"8\" filter=\"url(#b)\"><circle cx=\"8\" cy=\"8\" r=\"5\" fill=\"#090\"/></marker><path d=\"M10 20 L50 30 L85 80 L30 90\" fill=\"none\" stroke=\"#333\" marker-start=\"url(#ma)\" marker-mid=\"url(#me)\" marker-end=\"url(#ma)\"/>"
    )));
    v.push(doc(&format!(
        "{blur}<filter id=\"g\" x=\"-.2\" y=\"-.2\" width=\"1.4\" height=\"1.4\"><feGaussianBlur stdDeviation=\"2\"/></filter><pattern id=\"pm\" width=\"6\" height=\"6\" patternUnits=\"userSpaceOnUse\"><rect width=\"3\" height=\"3\" fill=\"#00f\" filter=\"url(#b)\"/></pattern><marker id=\"in\" markerWidth=\"6\" markerHeight=\"6\" refX=\"3\" refY=\"3\" markerUnits=\"userSpaceOnUse\"><rect width=\"6\" height=\"6\" fill=\"#f80\" filter=\"url(#b)\"/></marker><marker id=\"mo\" markerWidth=\"20\" markerHeight=\"20\" refX=\"10\" refY=\"10\" orient=\"auto\" markerUnits=\"userSpaceOnUse\"><path d=\"M2 10 H18\" stroke=\"#000\" marker-end=\"url(#in)\" filter=\"url(#g)\"/><rect x=\"4\" y=\"4\" width=\"8\" height=\"8\" fill=\"url(#pm)\"/></marker><g transform=\"rotate(15 50 50)\" filter=\"url(#g)\"><path d=\"M15 20 L60 35 L80 85\" fill=\"none\" stroke=\"#555\" stroke-width=\"2\" marker-start=\"url(#mo)\" marker-mid=\"url(#mo)\" marker-end=\"url(#mo)\"/></g>"
    )));
    // 使う所が格子の端をまたぐタイル（参照が 1 つで格子より小さく、格子に揃わない）の中の大きなぼかし。中身は linearRGB の
    // グラデーション（D2b2 の 1 回目のレビューの重大の形）。x だけまたぐものも
    v.push(doc_sized(
        "<radialGradient id=\"g\" color-interpolation=\"linearRGB\"><stop offset=\"0\" stop-color=\"#fff\"/><stop offset=\".6\" stop-color=\"#f80\"/><stop offset=\"1\" stop-color=\"#804\"/></radialGradient><filter id=\"b\"><feGaussianBlur stdDeviation=\"20\"/></filter><pattern id=\"p\" x=\"13\" y=\"7\" width=\"50\" height=\"50\" patternUnits=\"userSpaceOnUse\"><g filter=\"url(#b)\"><circle cx=\"20\" cy=\"25\" r=\"24\" fill=\"url(#g)\"/><circle cx=\"23\" cy=\"23\" r=\"23\" fill=\"url(#g)\"/><circle cx=\"26\" cy=\"21\" r=\"22\" fill=\"url(#g)\"/><circle cx=\"29\" cy=\"19\" r=\"21\" fill=\"url(#g)\"/><circle cx=\"32\" cy=\"17\" r=\"20\" fill=\"url(#g)\"/><circle cx=\"35\" cy=\"15\" r=\"19\" fill=\"url(#g)\"/></g></pattern><rect x=\"5\" y=\"5\" width=\"40\" height=\"40\" fill=\"url(#p)\"/>",
        200,
        200,
    ));
    v.push(doc(&format!(
        "{blur}<linearGradient id=\"lg\" color-interpolation=\"linearRGB\"><stop stop-color=\"#000\"/><stop offset=\".3\" stop-color=\"#4b6f11\"/><stop offset=\".7\" stop-color=\"#96de22\"/><stop offset=\"1\" stop-color=\"#e14d33\"/></linearGradient><filter id=\"B\" x=\"-1\" y=\"-1\" width=\"3\" height=\"3\"><feGaussianBlur stdDeviation=\"25\"/></filter><pattern id=\"px\" x=\"13\" width=\"50\" height=\"50\" patternUnits=\"userSpaceOnUse\"><g filter=\"url(#B)\"><rect width=\"48\" height=\"45\" fill=\"url(#lg)\"/><rect x=\"2\" y=\"3\" width=\"48\" height=\"45\" fill=\"url(#lg)\"/></g><g transform=\"rotate(30 25 25)\" filter=\"url(#b)\"><rect x=\"15\" y=\"15\" width=\"20\" height=\"20\" fill=\"url(#lg)\"/></g></pattern><rect x=\"5\" y=\"10\" width=\"30\" height=\"30\" fill=\"url(#px)\"/>"
    )));
    // pattern の中の marker の filter（タイルの手間の勘定と marker の歩きが重なる道。D2b2 の 2 回目のレビュー）。使う所が
    // 格子の端をまたぐものとまたがないもの
    v.push(doc(&format!(
        "{blur}<marker id=\"pk\" markerWidth=\"8\" markerHeight=\"8\" refX=\"4\" refY=\"4\" orient=\"auto\" filter=\"url(#b)\"><path d=\"M0 0 L8 4 L0 8z\" fill=\"#c30\" style=\"filter: blur(.5px)\"/></marker><pattern id=\"pq\" x=\"13\" y=\"7\" width=\"40\" height=\"40\" patternUnits=\"userSpaceOnUse\"><path d=\"M5 30 L20 8 L35 25\" fill=\"none\" stroke=\"#333\" marker-start=\"url(#pk)\" marker-mid=\"url(#pk)\" marker-end=\"url(#pk)\"/></pattern><rect x=\"5\" width=\"35\" height=\"45\" fill=\"url(#pq)\"/>"
    )));
    v.push(doc(&format!(
        "{blur}<marker id=\"pk\" markerWidth=\"8\" markerHeight=\"8\" refX=\"4\" refY=\"4\" orient=\"auto\"><path d=\"M0 0 L8 4 L0 8z\" fill=\"#c30\" filter=\"url(#b)\"/></marker><pattern id=\"pq\" width=\"40\" height=\"40\" patternUnits=\"userSpaceOnUse\"><path d=\"M5 30 L20 8 L35 25\" fill=\"none\" stroke=\"#333\" marker-start=\"url(#pk)\" marker-mid=\"url(#pk)\" marker-end=\"url(#pk)\"/></pattern><rect x=\"3\" y=\"3\" width=\"30\" height=\"30\" fill=\"url(#pq)\"/>"
    )));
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

/// 1 つの要素の filter の並びは前から順に掛かる：url の filter のあとの CSS の関数は、その filter の末に足したプリミティブ
/// （空間は最後のプリミティブの空間）と同じ画素で、sRGB の url の filter なら入れ子の群とも同じ（Chrome と同じ。ADR-207 (17)）。
/// 中身のない filter は何も描かない。
#[test]
fn filter_lists_and_nesting() {
    let o = "<filter id=\"o\" x=\"-1\" y=\"-1\" width=\"3\" height=\"3\"><feOffset dx=\"10\" dy=\"-5\"/></filter><filter id=\"ob\" x=\"-1\" y=\"-1\" width=\"3\" height=\"3\"><feOffset dx=\"10\" dy=\"-5\"/><feGaussianBlur stdDeviation=\"1.5\"/></filter><filter id=\"os\" x=\"-1\" y=\"-1\" width=\"3\" height=\"3\" color-interpolation-filters=\"sRGB\"><feOffset dx=\"10\" dy=\"-5\"/></filter>";
    let rect = "<rect x=\"40\" y=\"40\" width=\"20\" height=\"20\" fill=\"#08f\"";
    let list = render(&doc(&format!("{o}{rect} style=\"filter: url(#o) blur(1.5px)\"/>")));
    assert_eq!(list, render(&doc(&format!("{o}{rect} filter=\"url(#ob)\"/>"))));
    let nested = render(&doc(&format!("{o}<g style=\"filter: blur(1.5px)\">{rect} filter=\"url(#o)\"/></g>")));
    assert!(list != nested, "linearRGB のぼかし");
    let srgb = render(&doc(&format!("{o}{rect} style=\"filter: url(#os) blur(1.5px)\"/>")));
    assert_eq!(srgb, render(&doc(&format!("{o}<g style=\"filter: blur(1.5px)\">{rect} filter=\"url(#os)\"/></g>"))));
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

/// 軸に平行でない変形の filter は局所の面で描く（M4 の単位 D2b。ADR-198 (4)(a)）：90° の回転は画素の中心が画素の中心へ写る
/// ので、格子で求めた絵を回したものと同じ。ほかの回転では中身の内は塗りの色のまま、ずらしは利用者の座標の向き。x と y で違う
/// σ は利用者の軸に沿う。逆にできない変形は何も描かない（Chrome と同じ）。
#[test]
fn rotated_filters_draw_on_a_local_surface() {
    let o = "<filter id=\"o\" x=\"-1\" y=\"-1\" width=\"3\" height=\"3\"><feOffset dx=\"10\" dy=\"4\"/></filter>";
    let b =
        "<filter id=\"b\" x=\"-1\" y=\"-1\" width=\"3\" height=\"3\"><feGaussianBlur stdDeviation=\"5 0\"/></filter>";
    // 90°：(x, y) → (70 − y, x)。格子で求めたもの（回さない文書）を同じに回して比べる
    let flat = render(&doc(&format!(
        "{o}{b}<g filter=\"url(#b)\"><rect x=\"20\" y=\"30\" width=\"25\" height=\"15\" fill=\"#08f\" filter=\"url(#o)\"/></g>"
    )));
    let turned = render(&doc(&format!(
        "{o}{b}<g transform=\"translate(70 0) rotate(90)\"><g filter=\"url(#b)\"><rect x=\"20\" y=\"30\" width=\"25\" height=\"15\" fill=\"#08f\" filter=\"url(#o)\"/></g></g>"
    )));
    for y in 0..70u32 {
        for x in 0..70u32 {
            assert_eq!(at(&turned, 69 - y, x), at(&flat, x, y), "({x}, {y})");
        }
    }
    // 30°：ずらしは利用者の座標の向き（中身の内は塗りの色のまま、元の所は空く）
    let t = |s: &str| format!("<g transform=\"translate(30 20) rotate(30)\">{s}</g>");
    let rot = render(&doc(&format!("{o}{}", t("<rect width=\"30\" height=\"20\" fill=\"#08f\" filter=\"url(#o)\"/>"))));
    let moved = render(&doc(&t("<rect x=\"10\" y=\"4\" width=\"30\" height=\"20\" fill=\"#08f\"/>")));
    let mut inside = 0;
    for y in 0..100u32 {
        for x in 0..100u32 {
            let (a, m) = (at(&rot, x, y), at(&moved, x, y));
            if m == [0, 136, 255, 255] {
                // 双線形は端の 1 画素の内だけをぼかす：中身の深い所は同じ
                let deep = [(-2i32, 0i32), (2, 0), (0, -2), (0, 2)]
                    .iter()
                    .all(|&(dx, dy)| at(&moved, (x as i32 + dx) as u32, (y as i32 + dy) as u32) == m);
                if deep {
                    assert_eq!(a, m, "({x}, {y})");
                    inside += 1;
                }
            } else if m == CLEAR {
                assert!(a[3] < 255, "({x}, {y}) {a:?}");
            }
        }
    }
    assert!(inside > 200, "{inside}");
    // x だけのぼかしを 90° 回すと、描く先では y に広がる
    let bar = render(&doc(&format!(
        "{b}<g transform=\"translate(80 10) rotate(90)\"><rect x=\"30\" y=\"20\" width=\"10\" height=\"10\" fill=\"#000\" filter=\"url(#b)\"/></g>"
    )));
    // 中身は描く先の x ∈ [50, 60)・y ∈ [40, 50)（(x, y) → (80 − y, 10 + x)）
    assert!(at(&bar, 55, 35)[3] > 0 && at(&bar, 55, 54)[3] > 0, "y に広がる");
    assert_eq!((at(&bar, 47, 45)[3], at(&bar, 62, 45)[3]), (0, 0), "x には広がらない");
    // 逆にできない変形・極小の拡大は何も描かず、断らない
    let none = render(&doc(&format!(
        "{b}<g transform=\"matrix(1 1 1 1 10 10)\"><rect width=\"30\" height=\"30\" fill=\"#f00\" filter=\"url(#b)\"/></g>"
    )));
    assert!(none.0.iter().all(|&v| v == 0));
}

/// 局所の面の 1 回目のレビュー（D2b1）の重大の照らし：(1) 写した点が有限でない極端な斜めは、赤の feFlood のほかの色（不透明な
/// 白など）を描かない (2) 利用者の座標が大きい回した要素も描き、原点の近くに置いた同じ形と同じ（局所の格子を整数ずらす）。
#[test]
fn local_surfaces_survive_extreme_coordinates() {
    let flood = "<filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"50\" height=\"50\"><feFlood flood-color=\"#f00\"/></filter>";
    for m in ["1 0 1e307 1 0 0", "1 0 1e308 1 0 0", "1e308 0 -1e308 1 0 0"] {
        let img = render(&doc(&format!(
            "{flood}<g transform=\"matrix({m})\"><rect width=\"10\" height=\"10\" filter=\"url(#f)\"/></g>"
        )));
        assert!(img.0.chunks(4).all(|p| p[1] == 0 && p[2] == 0), "{m}");
    }
    let blur =
        "<filter id=\"b\" x=\"-1\" y=\"-1\" width=\"3\" height=\"3\"><feGaussianBlur stdDeviation=\"2\"/></filter>";
    for (deg, k) in [(10, 5_000_000), (35, -3_000_000), (90, 20_000_000)] {
        let far = render(&doc(&format!(
            "{blur}<g transform=\"rotate({deg} 50 50) translate({} 0)\"><rect x=\"{k}\" y=\"20\" width=\"40\" height=\"30\" fill=\"#08f\" filter=\"url(#b)\"/></g>",
            -k
        )));
        let near = render(&doc(&format!(
            "{blur}<g transform=\"rotate({deg} 50 50)\"><rect y=\"20\" width=\"40\" height=\"30\" fill=\"#08f\" filter=\"url(#b)\"/></g>"
        )));
        assert!(far.0.iter().any(|&v| v != 0), "{deg}° {k}：描く");
        let max = far.0.iter().zip(&near.0).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
        assert!(max <= 1, "{deg}° {k}：差 {max}");
    }
}

/// 局所の面の 2 回目のレビュー（D2b1）の重大の照らし：(1) 斜め・回したあとの一様でない拡大の局所の面の中の non-scaling の
/// 線は、描く先で filter のないときと同じ太さ（外形を描く先で作る。Chrome と同じ）(2) 局所の面の中の、面と同じ変形の filter
/// （子の群・CSS の並び）は面の局所の格子でちょうど求める（領域が利用者の原点から始まる feFlood が 1 列ずれない）。
#[test]
fn local_surfaces_keep_device_strokes_and_exact_nesting() {
    let id = "<filter id=\"z\"><feOffset dx=\"0\"/></filter>";
    for t in ["skewX(30)", "scale(1 .5) rotate(25)", "rotate(30)", "skewY(-40) scale(2 1)"] {
        let body = |f: &str| {
            format!(
                "{id}<g transform=\"translate(20 20) {t}\" {f}><path d=\"M0 10H60M10 0V60M0 0L50 50\" fill=\"none\" stroke=\"#000\" stroke-width=\"4\" vector-effect=\"non-scaling-stroke\"/></g>"
            )
        };
        let (with, without) = (render(&doc(&body("filter=\"url(#z)\""))), render(&doc(&body(""))));
        let sum = |img: &(Vec<u8>, u32)| img.0.chunks(4).map(|p| u64::from(p[3])).sum::<u64>();
        let (a, b) = (sum(&with), sum(&without));
        // 双線形の写しの縁の分だけ違ってよい（α の和の 2% まで）
        assert!(a.abs_diff(b) * 50 <= b, "{t}：α の和 {a} 対 {b}");
    }
    // 外の filter の領域は広く（既定の領域は中身の外接矩形の 120% で、中の feFlood を切る）
    let flood = |body: &str| {
        render(&doc(&format!(
            "{ORIGIN}<filter id=\"z\" filterUnits=\"userSpaceOnUse\" x=\"-100\" y=\"-100\" width=\"300\" height=\"300\"><feOffset dx=\"0\"/></filter>{body}"
        )))
    };
    for deg in (1..90).chain([137, 200, 311]) {
        let one = flood(&format!(
            "<g transform=\"rotate({deg} 50 50)\" filter=\"url(#a)\"><rect width=\"10\" height=\"10\"/></g>"
        ));
        // 外の局所の面（単位のずらし）の中の、同じ変形の子の群の filter と CSS の並び
        let nested = flood(&format!(
            "<g transform=\"rotate({deg} 50 50)\" filter=\"url(#z)\"><g filter=\"url(#a)\"><rect width=\"10\" height=\"10\"/></g></g>"
        ));
        let list = flood(&format!(
            "<g transform=\"rotate({deg} 50 50)\"><rect width=\"10\" height=\"10\" style=\"filter: url(#a) url(#z)\"/></g>"
        ));
        assert!(one.0.iter().any(|&v| v != 0), "{deg}°");
        assert!(nested.0 == one.0, "{deg}°：子の群");
        assert!(list.0 == one.0, "{deg}°：CSS の並び");
    }
}

/// 局所の面の 3 回目のレビュー（D2b1）：整数の縁は回転の列の長さの丸めの残りで外へ出ない、線形の部分が面と同じ子（translate
/// の群）の filter は格子のまま、non-scaling の細い線は描く先 → 局所で太さを測る、最後の写しは置いた空間で混ぜる。
#[test]
fn local_surfaces_follow_chrome_rounding_and_color_space() {
    let alpha = |img: &(Vec<u8>, u32)| img.0.chunks(4).map(|p| u64::from(p[3])).sum::<u64>();
    // 回転の下の 60 × 60 の領域の feFlood：α の和は面積（1 行外へ出れば 60 × 255 多い。双線形の写しの標本の分は 45° で 6 画素
    // ほど）
    for deg in [3, 4, 6, 7, 10, 17, 18, 20, 29, 30, 40, 45, 77] {
        let img = render(&doc_sized(
            &format!(
                "<filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"30\" y=\"30\" width=\"60\" height=\"60\"><feFlood flood-color=\"#f00\"/></filter><g transform=\"rotate({deg} 60 60)\"><rect x=\"40\" y=\"40\" width=\"40\" height=\"40\" filter=\"url(#f)\"/></g>"
            ),
            120,
            120,
        ));
        let a = alpha(&img);
        assert!(a.abs_diff(3600 * 255) <= 20 * 255, "{deg}°：α の和 {a}");
    }
    // 格子（D2a）：viewBox の 10⁻¹⁵ のずらしで左の縁が 1 列外へ出ない
    let vb = render(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"110\" height=\"110\" viewBox=\"0 0 100 100\"><filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"10\" y=\"10\" width=\"40\" height=\"40\"><feFlood flood-color=\"#f00\"/></filter><rect x=\"20\" y=\"20\" width=\"20\" height=\"20\" filter=\"url(#f)\"/></svg>",
    );
    assert_eq!((at(&vb, 10, 30), at(&vb, 11, 30), at(&vb, 54, 30), at(&vb, 55, 30)), (CLEAR, RED, RED, CLEAR));
    assert_eq!((at(&vb, 30, 10), at(&vb, 30, 11)), (CLEAR, RED));
    // 外の局所の面（直交でない）の中の、translate の子の filter と、同じ絵を子の座標で書いたもの
    let z = "<filter id=\"z\" filterUnits=\"userSpaceOnUse\" x=\"-100\" y=\"-100\" width=\"300\" height=\"300\"><feOffset dx=\"0\"/></filter>";
    for (t, (dx, dy)) in [
        ("rotate(17 50 50) scale(1.3 0.7)", (10.3, 10.3)),
        ("rotate(40 50 50) scale(2 .5)", (-4.7, 22.1)),
        ("skewX(25) scale(.8 1.9)", (31.25, 3.5)),
    ] {
        let child = render(&doc(&format!(
            "{z}<filter id=\"a\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"20\" height=\"20\"><feFlood flood-color=\"#f00\"/></filter><g transform=\"{t}\" filter=\"url(#z)\"><g transform=\"translate({dx} {dy})\" filter=\"url(#a)\"><rect width=\"5\" height=\"5\"/></g></g>"
        )));
        let flat = render(&doc(&format!(
            "{z}<filter id=\"a\" filterUnits=\"userSpaceOnUse\" x=\"{dx}\" y=\"{dy}\" width=\"20\" height=\"20\"><feFlood flood-color=\"#f00\"/></filter><g transform=\"{t}\" filter=\"url(#z)\"><g filter=\"url(#a)\"><rect x=\"{dx}\" y=\"{dy}\" width=\"5\" height=\"5\"/></g></g>"
        )));
        let worst = child.0.iter().zip(&flat.0).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
        assert!(alpha(&flat) > 0 && worst <= 2, "{t}：子の座標で書いた絵との差 {worst}");
    }
    // non-scaling の 0.6 の細い線：回した面の中は描く先 → 局所で測った太さの α（回転 17° で 1.07 倍。Chrome と同じ）、斜めの
    // 面の中は描く先で太い線（filter なしと同じくらいの濃さ）
    let lines = "<path d=\"M0 10H70M10 0V70M0 0L60 60M5 40 L70 30\" fill=\"none\" stroke=\"#000\" stroke-width=\"0.6\" vector-effect=\"non-scaling-stroke\"/>";
    let thin = |t: &str, f: &str| {
        alpha(&render(&doc_sized(
            &format!(
                "<filter id=\"z\" x=\"-30%\" y=\"-30%\" width=\"160%\" height=\"160%\"><feOffset dx=\"0\"/></filter><g transform=\"{t}\" {f}>{lines}</g>"
            ),
            120,
            120,
        )))
    };
    let (rw, ro) = (thin("translate(25 10) rotate(17)", "filter=\"url(#z)\""), thin("translate(25 10) rotate(17)", ""));
    assert!(rw * 100 >= ro * 104 && rw * 100 <= ro * 110, "回転：{rw} 対 {ro}");
    let (sw, so) = (
        thin("translate(20 20) skewX(60) scale(1 .5)", "filter=\"url(#z)\""),
        thin("translate(20 20) skewX(60) scale(1 .5)", ""),
    );
    assert!(sw * 100 >= so * 90 && sw * 100 <= so * 112, "斜め：{sw} 対 {so}");
    // linearRGB の feMerge の白と黒の縁は linear のまま混ぜてから sRGB に戻す：linear の光の和は白い面の面積（sRGB で混ぜると
    // 縁が暗く 2% 少ない）
    let merge = render(&doc_sized(
        "<filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"120\" height=\"120\"><feFlood flood-color=\"#fff\" x=\"30\" y=\"30\" width=\"30\" height=\"60\" result=\"w\"/><feMerge><feMergeNode in=\"SourceGraphic\"/><feMergeNode in=\"w\"/></feMerge></filter><g transform=\"rotate(10 60 60)\" filter=\"url(#f)\"><rect x=\"20\" y=\"20\" width=\"80\" height=\"80\" fill=\"#000\"/></g>",
        120,
        120,
    ));
    // 回した・斜めの面の端数の不透明度の feFlood の中は一様（α × 255 が x.5 ちょうど：D2b1 の 4 回目のレビュー）
    for (t, op, a) in [
        ("rotate(17 50 50)", "0.5", 128u8),
        ("rotate(25 50 50) translate(50 50) skewX(20) translate(-50 -50)", "0.3", 77),
        ("rotate(40 50 50)", "0.9", 230),
    ] {
        let img = render(&doc(&format!(
            "<filter id=\"f\" x=\"0\" y=\"0\" width=\"1\" height=\"1\"><feFlood flood-color=\"#00f\" flood-opacity=\"{op}\"/></filter><g transform=\"{t}\"><rect x=\"25\" y=\"25\" width=\"50\" height=\"50\" filter=\"url(#f)\"/></g>"
        )));
        for y in 40..60 {
            for x in 40..60 {
                assert_eq!(at(&img, x, y), [0, 0, a, a], "{t}・{op}：({x}, {y})");
            }
        }
    }
    let s2l = |u: f64| if u <= 0.04045 { u / 12.92 } else { ((u + 0.055) / 1.055).powf(2.4) };
    let light: f64 = merge.0.chunks(4).map(|p| s2l(f64::from(p[0]) / 255.0)).sum();
    assert!((light - 1800.0).abs() <= 2.0, "linear の光の和 {light}");
}

/// pattern のタイルと marker の中身の filter（M4 の単位 D2b2）：格子に揃ったタイルの中身の filter は、同じ中身をキャンバスに
/// 描いたものとビットで同じ（タイルの中の回した filter の局所の面も）。窓が格子の一部のタイル（中身の要る範囲だけを描く）は、
/// 窓が格子の全体のタイルとビットで同じ（D2b2 の 1 回目のレビュー）。marker の
/// 中身の filter と marker の要素自身の filter（Chrome は効かせる）も、頂点へ写した同じ中身と同じ。回した filter の群の中の
/// marker の中身は、同じ所へ置いた中身とほぼ同じ（局所の写しの丸めの残りの分だけ違いうる）。
#[test]
fn pattern_and_marker_contents_draw_filters() {
    let blur = "<filter id=\"b\" x=\"-1\" y=\"-1\" width=\"3\" height=\"3\"><feGaussianBlur stdDeviation=\"2\"/><feOffset dx=\"2\" dy=\"1\"/></filter>";
    // pattern：タイル 50 × 50（原点を (13, 7) にずらし、窓が格子の端をまたぐ）。ぼかしはタイルの内に収まる
    for content in [
        "<rect x=\"15\" y=\"15\" width=\"20\" height=\"20\" fill=\"#08f\" filter=\"url(#b)\"/>",
        "<g transform=\"rotate(20 25 25)\"><rect x=\"15\" y=\"15\" width=\"18\" height=\"18\" fill=\"#0a0\" filter=\"url(#b)\"/></g>",
    ] {
        let tiled = render(&doc(&format!(
            "{blur}<pattern id=\"p\" x=\"13\" y=\"7\" width=\"50\" height=\"50\" patternUnits=\"userSpaceOnUse\">{content}</pattern><rect width=\"100\" height=\"100\" fill=\"url(#p)\"/>"
        )));
        let flat = render(&doc(&format!("{blur}{content}")));
        let mut painted = 0;
        for y in 0..100u32 {
            for x in 0..100u32 {
                let want = at(&flat, (x + 50 - 13) % 50, (y + 50 - 7) % 50);
                assert_eq!(at(&tiled, x, y), want, "({x}, {y}) {content}");
                painted += usize::from(want[3] > 0);
            }
        }
        assert!(painted > 1000, "{painted}");
        // 参照が 1 つのもの（格子の中に収まって窓が格子の一部になるもの：中身のぼかしの途中で切る・横だけまたぐもの・縦横に
        // またぐもの）と、離れた所に参照を足して窓を格子の全体にしたもの（参照の矩形の中は同じ）
        for used in [
            "x=\"30\" y=\"20\" width=\"15\" height=\"20\"",
            "x=\"5\" y=\"20\" width=\"40\" height=\"30\"",
            "x=\"5\" width=\"40\" height=\"45\"",
        ] {
            let one = format!(
                "{blur}<pattern id=\"p\" x=\"13\" y=\"7\" width=\"50\" height=\"50\" patternUnits=\"userSpaceOnUse\">{content}</pattern><rect {used} fill=\"url(#p)\"/>"
            );
            let part = render(&doc(&one));
            let whole = render(&doc(&one.replace(
                "</pattern>",
                "</pattern><rect x=\"60\" y=\"60\" width=\"40\" height=\"40\" fill=\"url(#p)\"/>",
            )));
            for y in 0..55u32 {
                for x in 0..55u32 {
                    assert_eq!(at(&part, x, y), at(&whole, x, y), "{used} ({x}, {y}) {content}");
                }
            }
            assert!(part.0.chunks(4).filter(|p| p[3] > 0).count() > 250, "{used} {content}");
        }
    }
    // marker：中身の filter と、marker の要素自身の filter。頂点 (20, 30) と (70, 60) へ写した同じ中身と同じ
    let inner = "<rect x=\"5\" y=\"5\" width=\"10\" height=\"10\" fill=\"#f80\"/>";
    let filtered = "<rect x=\"5\" y=\"5\" width=\"10\" height=\"10\" fill=\"#f80\" filter=\"url(#b)\"/>";
    let at_vertices =
        |s: &str| format!("<g transform=\"translate(20 30)\">{s}</g><g transform=\"translate(70 60)\">{s}</g>");
    let path = "<path d=\"M20 30 L70 60\" fill=\"none\" marker-start=\"url(#m)\" marker-end=\"url(#m)\"/>";
    for (attrs, body, direct) in [
        ("", filtered, at_vertices(filtered)),
        (" filter=\"url(#b)\"", inner, at_vertices(&format!("<g filter=\"url(#b)\">{inner}</g>"))),
    ] {
        let marked = render(&doc(&format!(
            "{blur}<marker id=\"m\" markerWidth=\"30\" markerHeight=\"30\" markerUnits=\"userSpaceOnUse\" overflow=\"visible\"{attrs}>{body}</marker>{path}"
        )));
        let want = render(&doc(&format!("{blur}{direct}")));
        assert_eq!(marked.0, want.0, "{attrs} {body}");
        assert!(want.0.chunks(4).filter(|p| p[3] > 0).count() > 400);
    }
    // 回した filter の群の中の marker の中身の filter（局所の面の中の型紙の中の filter の層）
    let g = |s: &str| format!("<g transform=\"rotate(25 50 50)\" filter=\"url(#b)\">{s}</g>");
    let marked = render(&doc(&format!(
        "{blur}<marker id=\"m\" markerWidth=\"30\" markerHeight=\"30\" markerUnits=\"userSpaceOnUse\" overflow=\"visible\">{filtered}</marker>{}",
        g(path)
    )));
    let want = render(&doc(&format!("{blur}{}", g(&at_vertices(filtered)))));
    let worst = marked.0.iter().zip(&want.0).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
    assert!(worst <= 2, "差の最大 {worst}");
    assert!(want.0.chunks(4).filter(|p| p[3] > 0).count() > 400);
}

/// タイルの filter の中身は、使う所が格子の端をまたいでも 1 度だけ描く（窓が格子の中の 1 つの矩形。ADR-218）：またいでもまたがなく
/// ても、計画の見積もりは中身を 1 度描く分で、計画と描く段が見積もりの内で通る。
#[test]
fn wrapped_tiles_draw_their_filters_once() {
    let content = "<filter id=\"B\" x=\"-1\" y=\"-1\" width=\"3\" height=\"3\"><feGaussianBlur stdDeviation=\"6\"/></filter><linearGradient id=\"lg\" color-interpolation=\"linearRGB\"><stop stop-color=\"#000\"/><stop offset=\"1\" stop-color=\"#e14d33\"/></linearGradient>";
    let tile = "<g filter=\"url(#B)\"><rect x=\"5\" y=\"5\" width=\"40\" height=\"40\" fill=\"url(#lg)\"/><rect x=\"10\" y=\"8\" width=\"35\" height=\"30\" fill=\"url(#lg)\"/></g>";
    let plan_work = |x: u32| {
        let src = doc(&format!(
            "{content}<pattern id=\"p\" x=\"{x}\" width=\"50\" height=\"50\" patternUnits=\"userSpaceOnUse\">{tile}</pattern><rect x=\"10\" y=\"10\" width=\"25\" height=\"25\" fill=\"url(#p)\"/>"
        ));
        let mut data = vec![0u8, 0, 0, 0];
        data.extend_from_slice(src.as_bytes());
        assert_eq!(crate::fuzzing::render_ops(&data).check, crate::fuzzing::Check::Ok, "{src}");
        tree(&src).unwrap().estimate(&RenderOptions::DEFAULT, &Never).unwrap().plan.work
    };
    // 原点 0：窓は格子の [9, 36) あたり（またがない）。原点 20：[−11, 16) を格子に写して端をまたぐ（窓は全体）。違いは窓の大きさ
    // に依る分（画素を 0 で埋める・行の置き場）だけ
    let (inside, wraps) = (plan_work(0), plan_work(20));
    assert!(inside < wraps && wraps - inside < inside / 50, "またがない {inside}・またぐ {wraps}");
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
