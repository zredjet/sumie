#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::indexing_slicing,
    clippy::float_cmp,
    clippy::unwrap_used,
    clippy::panic,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation
)]

//! 画像の試験（M3 の C7。ADR-172）：デコーダの口・data: の URL・同じ値の重なり・報告・誤りの移し・描く段の確かめ。

use crate::cancel::Never;
use crate::doc::Watch;
use crate::error::{Error, Feature, Later};
use crate::report::WarningKind;
use crate::style::ParseOptions;
use crate::{ImageDecoder, ImageError, PixelSize, PixmapMut, Resources};
use sumie_testkit::png_stored;

/// testkit の無圧縮の PNG のデコーダ（呼んだ回数を数える）。
struct TestPng {
    calls: std::sync::atomic::AtomicU32,
}

impl TestPng {
    fn new() -> TestPng {
        TestPng { calls: std::sync::atomic::AtomicU32::new(0) }
    }
}

impl ImageDecoder for TestPng {
    fn id(&self) -> &str {
        png_stored::ID
    }

    fn size(&self, mime: &str, data: &[u8]) -> Result<PixelSize, ImageError> {
        if mime == "image/x-unsupported" {
            return Err(ImageError::Unsupported);
        }
        if mime == "image/x-limit" {
            return Err(ImageError::Limit);
        }
        // 大きさを 0 と言う・大きさは言うが読めない
        if mime == "image/x-zero" {
            return Ok(PixelSize { width: 0, height: 3 });
        }
        if mime == "image/x-bad-decode" || mime == "image/x-decode-limit" {
            return Ok(PixelSize { width: 2, height: 2 });
        }
        let (width, height) = png_stored::size(data).ok_or(ImageError::Invalid)?;
        Ok(PixelSize { width, height })
    }

    fn decode(&self, mime: &str, data: &[u8], out: &mut PixmapMut<'_>) -> Result<(), ImageError> {
        self.calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if mime == "image/x-bad-decode" {
            // 途中まで書いてから壊れていると言う（書いた画素を描かない）
            out.data.fill(255);
            return Err(ImageError::Invalid);
        }
        if mime == "image/x-decode-limit" {
            return Err(ImageError::Limit);
        }
        let stride = out.stride();
        png_stored::decode(data, out.data, stride).ok_or(ImageError::Invalid)
    }
}

fn tex(w: u32, h: u32) -> Vec<[u8; 4]> {
    (0..w * h)
        .map(|i| {
            let (x, y) = (i % w, i / w);
            let v = ((x * 37 + y * 91 + x * y * 7 + 13) % 256) as u8;
            [v, (((x / 3) + (y / 2)) % 2 * 255) as u8, 255 - v, 255]
        })
        .collect()
}

fn url(w: u32, h: u32) -> String {
    png_stored::data_url(w, h, &tex(w, h))
}

fn svg(body: &str) -> String {
    format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"60\" height=\"60\">{body}</svg>")
}

/// 読んで木を作る（見積もり ≥ 実際と、見積もりの上限で作っても同じを確かめる）。
fn build_with(src: &str, res: &Resources<'_>) -> Result<crate::tree::Tree, Error> {
    let d = crate::doc::parse(src.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
    let est = d.estimate_build(res, &Never);
    let mut w = Watch::default();
    let r = d.build_watch(res, &Never, &mut w);
    if let (Ok(e), Ok(t)) = (&est, &r) {
        assert!(w.work <= e.work, "手間の見積もり {} < 実際 {}: {src}", e.work, w.work);
        assert!(w.peak <= e.peak_bytes, "確保の見積もり {} < 実際 {}: {src}", e.peak_bytes, w.peak);
        assert!(t.held_bytes() <= e.result_bytes, "結果の見積もり {} < 実際 {}", e.result_bytes, t.held_bytes());
        assert!(w.max_spend < crate::budget::CANCEL_INTERVAL);
        let t2 = d.build(res, &Never).unwrap();
        assert_eq!(t2.image_px.as_slice(), t.image_px.as_slice());
    }
    if let (Err(a), Err(b)) = (&est, &r) {
        assert_eq!(a, b);
    }
    match (est, r) {
        (Err(e), _) => Err(e),
        (Ok(_), r) => r,
    }
}

#[test]
fn images_need_a_decoder_and_report_it() {
    let doc = svg(&format!("<image href=\"{}\" width=\"20\" height=\"20\"/>", url(4, 4)));
    let d = crate::doc::parse(doc.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
    assert!(matches!(
        d.estimate_build(&Resources::NONE, &Never),
        Err(Error::Unsupported(u)) if u.feature == Feature::Image
    ));
    let dec = TestPng::new();
    let t = build_with(&doc, &Resources::with_images(&dec)).unwrap();
    assert_eq!(t.report().image_decoder(), Some(png_stored::ID));
    assert_eq!(t.images.len(), 1);
    assert_eq!(t.image_px.len(), 4 * 4 * 4);
    assert_eq!(t.nodes.len(), 1);
    // 画像のない文書は、デコーダを渡しても識別子を載せない
    let t = build_with(&svg("<rect width=\"5\" height=\"5\"/>"), &Resources::with_images(&dec)).unwrap();
    assert_eq!(t.report().image_decoder(), None);
    // 外を指す href はデコーダがあっても描かずに、読まなかった参照に載せる
    let t =
        build_with(&svg("<image href=\"a.png\" width=\"20\" height=\"20\"/>"), &Resources::with_images(&dec)).unwrap();
    assert_eq!(t.nodes.len(), 0);
    assert_eq!(t.report().image_decoder(), None);
    assert_eq!(t.report().unread_refs().map(|u| u.href.to_vec()).collect::<Vec<_>>(), vec![b"a.png".to_vec()]);
    // 描く木に入らない画像（defs・display: none）は読まない
    let lone = svg(&format!(
        "<defs><image href=\"{0}\"/></defs><g style=\"display:none\"><image href=\"{0}\"/></g>",
        "data:image/png;base64,AAAA"
    ));
    let t = build_with(&lone, &Resources::NONE).unwrap();
    assert_eq!(t.nodes.len(), 0);
}

/// 大きな画像でも木を作る段の確保の山が見積もりの内（画素を詰めて写さない。C7 の照合で見つけた）。
#[test]
fn large_images_fit_build_estimates() {
    let dec = TestPng::new();
    let doc = svg(&format!(
        "<image href=\"{}\" width=\"60\" height=\"60\"/><symbol id=\"s\"><image href=\"{}\" width=\"100%\" height=\"100%\"/></symbol><use href=\"#s\" width=\"30\" height=\"30\"/>",
        url(128, 128),
        url(200, 160)
    ));
    let t = build_with(&doc, &Resources::with_images(&dec)).unwrap();
    assert_eq!(t.image_px.len(), (128 * 128 + 200 * 160) * 4);
}

#[test]
fn same_data_is_decoded_once() {
    let u = url(5, 3);
    let doc = svg(&format!(
        "<image id=\"a\" href=\"{u}\" width=\"10\" height=\"6\"/><use href=\"#a\" x=\"20\"/><use href=\"#a\" y=\"20\"/>\
         <image href=\"{u}\" x=\"30\" width=\"10\" height=\"6\"/><image href=\"{}\" y=\"40\"/>",
        url(2, 2)
    ));
    let dec = TestPng::new();
    let t = build_with(&doc, &Resources::with_images(&dec)).unwrap();
    assert_eq!(t.images.len(), 2);
    assert_eq!(t.nodes.len(), 5);
    // 見積もりは読まない（size だけ）。build の見張りつきと見積もりの上限つきで 1 度ずつ
    assert_eq!(dec.calls.load(std::sync::atomic::Ordering::Relaxed), 4);
}

/// 報告の警告（種類と位置）。
fn warnings(t: &crate::tree::Tree) -> Vec<(WarningKind, Option<u64>)> {
    t.report().warnings().map(|w| (w.kind, w.position)).collect()
}

/// `<image` の入力の位置（`k` 番目）。
fn image_pos(src: &str, k: usize) -> u64 {
    src.match_indices("<image").nth(k).unwrap().0 as u64
}

/// 壊れた画像は描かずに、要素ごとに警告を載せる（ADR-180）。
#[test]
fn broken_images_warn_without_drawing() {
    let dec = TestPng::new();
    let res = Resources::with_images(&dec);
    let one = |href: &str| svg(&format!("<image href=\"{href}\" width=\"9\" height=\"9\"/>"));
    // 壊れた data: の URL（base64 が解けない・`,` がない）はデコーダに渡さない。デコーダが壊れていると言う・大きさを 0 と
    // 言う・大きさは言うが読めない画像はデコーダに渡した（識別子を載せる）
    for (href, called) in [
        ("data:image/png;base64,Q", false),
        ("data:image/png;base64", false),
        ("data:image/png;base64,AAAA", true),
        ("data:image/x-zero,x", true),
        ("data:image/x-bad-decode,x", true),
        ("#a", false),
        (" #", false),
    ] {
        let src = one(href);
        let t = build_with(&src, &res).unwrap();
        assert_eq!(t.nodes.len(), 0, "{href}");
        assert_eq!(warnings(&t), vec![(WarningKind::BrokenImage, Some(image_pos(&src, 0)))], "{href}");
        assert_eq!(t.report().image_decoder().is_some(), called, "{href}");
        let p = t.plan(&crate::plan::RenderOptions::DEFAULT, &Never).unwrap();
        let mut px = vec![0u8; 60 * 60 * 4];
        p.render(&mut PixmapMut::new(&mut px, 60, 60, 60 * 4).unwrap(), &Never).unwrap();
        assert!(px.iter().all(|&c| c == 0), "{href}");
    }
    // `#` の href はデコーダがなくても警告（デコーダに渡さない）
    let src = one("#a");
    let t = build_with(&src, &Resources::NONE).unwrap();
    assert_eq!(warnings(&t), vec![(WarningKind::BrokenImage, Some(image_pos(&src, 0)))]);
    // 同じ値の要素はそれぞれに警告し、use の展開ごとには重ねない。描ける画像は描く。文書の段の警告と位置の順に並ぶ
    let u = url(2, 2);
    let src = svg(&format!(
        "<image id=\"a\" href=\"data:,x\" width=\"5\" height=\"5\"/><use href=\"#a\"/><use href=\"#a\"/>\
         <foo/><image href=\"{u}\" width=\"5\" height=\"5\"/><image href=\"data:,x\" x=\"9\" width=\"5\" height=\"5\"/>\
         <image href=\"#z\"/>"
    ));
    let t = build_with(&src, &res).unwrap();
    assert_eq!(t.nodes.len(), 1);
    let foo = src.find("<foo").unwrap() as u64;
    assert_eq!(
        warnings(&t),
        vec![
            (WarningKind::BrokenImage, Some(image_pos(&src, 0))),
            (WarningKind::UnknownElement, Some(foo)),
            (WarningKind::BrokenImage, Some(image_pos(&src, 2))),
            (WarningKind::BrokenImage, Some(image_pos(&src, 3))),
        ]
    );
    // 大きさは言うが読めない画像と同じ値の要素も描かない（先頭の印を受け継ぐ）。読めた画像はそのまま
    let src = svg(&format!(
        "<image href=\"data:image/x-bad-decode,x\" width=\"5\" height=\"5\"/><image href=\"{u}\" width=\"5\" \
         height=\"5\"/><image href=\"data:image/x-bad-decode,x\" y=\"9\" width=\"5\" height=\"5\"/>"
    ));
    let t = build_with(&src, &res).unwrap();
    assert_eq!(t.nodes.len(), 1);
    assert_eq!(
        warnings(&t),
        vec![
            (WarningKind::BrokenImage, Some(image_pos(&src, 0))),
            (WarningKind::BrokenImage, Some(image_pos(&src, 2))),
        ]
    );
    // 描く木に入らない壊れた画像は警告しない
    let t = build_with(&svg("<defs><image href=\"#a\"/><image href=\"data:,\"/></defs>"), &res).unwrap();
    assert!(warnings(&t).is_empty());
}

#[test]
fn image_errors_map_to_document_errors() {
    let dec = TestPng::new();
    let res = Resources::with_images(&dec);
    let err = |href: &str| build_with(&svg(&format!("<image href=\"{href}\" width=\"9\" height=\"9\"/>")), &res).err();
    // MIME の型が SVG（頭の空白で needs の判定をすり抜けても）は入れ子の SVG
    assert!(
        matches!(err("data: image/svg+xml,%3Csvg/%3E"), Some(Error::Unsupported(u)) if u.feature == Feature::NestedSvg)
    );
    assert!(
        matches!(err("data:image/svg+xml,%3Csvg/%3E"), Some(Error::Unsupported(u)) if u.feature == Feature::NestedSvg)
    );
    // デコーダの誤り
    assert!(
        matches!(err("data:image/x-unsupported,x"), Some(Error::Unsupported(u)) if u.feature == Feature::ImageFormat)
    );
    assert!(
        matches!(err("data:image/x-limit,x"), Some(Error::Limit(l)) if l.resource == crate::Resource::ImageDecoder)
    );
    // `decode` の上限は木を作る段の誤り（見積もりは通る）
    assert!(matches!(
        err("data:image/x-decode-limit,x"),
        Some(Error::Limit(l)) if l.resource == crate::Resource::ImageDecoder && l.stage == crate::Stage::Build
    ));
}

#[test]
fn image_geometry_follows_chrome() {
    let dec = TestPng::new();
    let res = Resources::with_images(&dec);
    let bounds = |body: &str| {
        let t = build_with(&svg(body), &res).unwrap();
        t.nodes.as_slice().iter().map(|n| [n.bounds.x0, n.bounds.y0, n.bounds.x1, n.bounds.y1]).collect::<Vec<_>>()
    };
    let u = url(8, 4);
    // auto は画像の大きさ、片方だけなら縦横の比（Chrome と同じ）
    assert_eq!(bounds(&format!("<image href=\"{u}\" x=\"3\" y=\"4\"/>")), vec![[3.0, 4.0, 11.0, 8.0]]);
    assert_eq!(bounds(&format!("<image href=\"{u}\" width=\"16\"/>")), vec![[0.0, 0.0, 16.0, 8.0]]);
    // meet は表示の領域の中の画像の矩形、slice は表示の領域
    assert_eq!(bounds(&format!("<image href=\"{u}\" width=\"20\" height=\"20\"/>")), vec![[0.0, 5.0, 20.0, 15.0]]);
    assert_eq!(
        bounds(&format!("<image href=\"{u}\" width=\"20\" height=\"20\" preserveAspectRatio=\"xMinYMin slice\"/>")),
        vec![[0.0, 0.0, 20.0, 20.0]]
    );
    // 幅か高さが 0・負は描かない。CSS の width・height も効く。overflow は効かない
    assert!(bounds(&format!("<image href=\"{u}\" width=\"0\" height=\"20\"/>")).is_empty());
    assert_eq!(
        bounds(&format!("<image href=\"{u}\" style=\"width:4px;height:4px\" preserveAspectRatio=\"none\"/>")),
        vec![[0.0, 0.0, 4.0, 4.0]]
    );
    assert_eq!(
        bounds(&format!(
            "<image href=\"{u}\" width=\"20\" height=\"20\" preserveAspectRatio=\"xMidYMid slice\" overflow=\"visible\"/>"
        )),
        vec![[0.0, 0.0, 20.0, 20.0]]
    );
    // 長さとして読めない属性は、同じ名前の CSS の宣言があれば無視し、なければ描かない（使うときに壊れた `var()` は auto）
    for (attr, css) in [("width", "height"), ("height", "width")] {
        for bad in ["foo", "var(--n,60px) !important"] {
            let get = |rule: &str| {
                bounds(&format!("<style>image{{{rule}}}</style><image href=\"{u}\" {attr}=\"{bad}\"/>")).len()
            };
            let shapes =
                [get(""), get(&format!("{css}:5px")), get(&format!("{attr}:5px")), get(&format!("{attr}:var(--q)"))];
            assert_eq!(shapes, [0, 0, 1, 1], "{attr} {bad}");
        }
    }
    // `use` の中では、書いてある場所でなく、描く場所の宣言で決める
    let used = |head: &str, width: &str, own: &str| {
        let image = format!("<image id=\"i\" href=\"{u}\" width=\"{width}\"/>");
        bounds(&format!("{head}<g style=\"--q:10dvw\"><defs>{image}</defs></g><use href=\"#i\" style=\"{own}\"/>"))
    };
    assert_eq!(used("", "var(--q)", "--q:16px"), vec![[0.0, 0.0, 16.0, 8.0]]);
    assert_eq!(used("", "var(--q)", "--p:16px"), vec![[0.0, 0.0, 8.0, 4.0]]);
    assert!(used("<style>defs>image{width:5px}</style>", "foo", "").is_empty());
    assert_eq!(used("<style>image{width:16px}defs>g{fill:red}</style>", "foo", "").len(), 1);
    // slice の写す部分は見える部分を外へ丸めた整数の矩形
    let t = build_with(
        &svg(&format!(
            "<image href=\"{}\" x=\"3\" y=\"4\" width=\"20\" height=\"10\" preserveAspectRatio=\"xMidYMid slice\"/>",
            url(64, 64)
        )),
        &res,
    )
    .unwrap();
    assert_eq!(&t.paints.as_slice()[0].geom[..4], &[0.0, 16.0, 64.0, 32.0]);
    // 塗りの `geom` の 5 つ目：写す元の矩形（丸める前の f32）が画像の全体でなければ 1（slice が画像を切る。要素を指す feImage の
    // 層の中で写す道を分ける：`plan::image::tile_path`。M4 の単位 E1c の 4 回目のレビュー）
    assert_eq!(t.paints.as_slice()[0].geom[4], 1.0);
    let cropped = |attrs: &str| {
        let t = build_with(&svg(&format!("<image href=\"{}\" {attrs}/>", url(64, 64))), &res).unwrap();
        t.paints.as_slice()[0].geom[4]
    };
    assert_eq!(cropped("width=\"20\" height=\"10\""), 0.0);
    assert_eq!(cropped("width=\"20\" height=\"10\" preserveAspectRatio=\"none\""), 0.0);
    assert_eq!(cropped("width=\"20\" height=\"10\" preserveAspectRatio=\"xMaxYMin meet\""), 0.0);
    assert_eq!(cropped("width=\"20\" height=\"20\" preserveAspectRatio=\"xMidYMid slice\""), 0.0);
    assert_eq!(cropped("width=\"20\" height=\"19.5\" preserveAspectRatio=\"xMinYMin slice\""), 1.0);
    assert_eq!(cropped("width=\"19.5\" height=\"20\" preserveAspectRatio=\"xMaxYMax slice\""), 1.0);
    // f32 で画像の全体に丸まる切り方は切らないのと同じ
    assert_eq!(cropped("width=\"30\" height=\"29.9999999\" preserveAspectRatio=\"xMidYMid slice\""), 0.0);
    // clipPath の中の画像は描かない。transform-box の要る変形はまだ描かない
    let t = build_with(
        &svg(&format!(
            "<clipPath id=\"c\"><image href=\"{u}\" width=\"9\" height=\"9\"/></clipPath><rect width=\"9\" height=\"9\" clip-path=\"url(#c)\"/>"
        )),
        &res,
    );
    assert!(t.is_ok());
    let r = build_with(
        &svg(&format!(
            "<image href=\"{u}\" width=\"9\" height=\"9\" style=\"transform-box:fill-box;transform:rotate(9deg)\"/>"
        )),
        &res,
    );
    assert!(matches!(r, Err(Error::Unsupported(u)) if u.feature == Feature::NotYet(Later::TransformBox)));
}

/// 描く段までの確かめ（見積もり ≥ 実際・範囲の描画が全体の切り出しと同じ・同じ入力で同じ画素）を、拡大・縮小（偶数と奇数の
/// 段）・回す・斜め・反転・slice・pixelated・pattern・mask・marker・不透明度・clip-path の画像で。
#[test]
fn images_pass_render_checks() {
    let dec = TestPng::new();
    let res = Resources::with_images(&dec);
    let (u9, u8_, u63, u64_) = (url(9, 9), url(8, 8), url(63, 63), url(64, 64));
    let docs = [
        format!("<image href=\"{u9}\" x=\"3.3\" y=\"5.7\" width=\"50\" height=\"45\" preserveAspectRatio=\"none\"/>"),
        format!(
            "<image href=\"{u63}\" width=\"31\" height=\"31\" preserveAspectRatio=\"none\"/><image href=\"{u63}\" x=\"32\" width=\"16\" height=\"16\" preserveAspectRatio=\"none\"/>"
        ),
        format!(
            "<image href=\"{u64_}\" x=\"3.3\" y=\"5.6\" width=\"24\" height=\"24\" preserveAspectRatio=\"none\" opacity=\".5\"/>"
        ),
        format!(
            "<g transform=\"rotate(30 30 30)\"><image href=\"{u64_}\" x=\"14\" y=\"14\" width=\"32\" height=\"32\" preserveAspectRatio=\"none\"/></g>"
        ),
        format!(
            "<g transform=\"matrix(0.25 0 0.4 0.3 5 5)\"><image href=\"{u64_}\" width=\"64\" height=\"64\" preserveAspectRatio=\"none\"/></g><g transform=\"translate(58 2) scale(-1 1)\"><image href=\"{u8_}\" width=\"20\" height=\"10\" preserveAspectRatio=\"none\"/></g>"
        ),
        format!(
            "<image href=\"{u63}\" x=\"3\" y=\"4\" width=\"20\" height=\"10\" preserveAspectRatio=\"xMidYMid slice\"/><image href=\"{u9}\" x=\"25\" y=\"25\" width=\"30\" height=\"30\" style=\"image-rendering:pixelated\"/>"
        ),
        format!(
            "<pattern id=\"p\" width=\"20\" height=\"20\" patternUnits=\"userSpaceOnUse\"><image href=\"{u8_}\" width=\"20\" height=\"20\" preserveAspectRatio=\"none\"/></pattern><rect width=\"50\" height=\"50\" fill=\"url(#p)\"/>"
        ),
        format!(
            "<mask id=\"m\"><image href=\"{u8_}\" width=\"40\" height=\"40\" preserveAspectRatio=\"none\"/></mask><rect width=\"40\" height=\"40\" fill=\"#06c\" mask=\"url(#m)\"/><clipPath id=\"c\"><circle cx=\"45\" cy=\"45\" r=\"12\"/></clipPath><image href=\"{u9}\" x=\"30\" y=\"30\" width=\"30\" height=\"30\" clip-path=\"url(#c)\"/>"
        ),
        format!(
            "<marker id=\"k\" markerWidth=\"10\" markerHeight=\"10\" refX=\"5\" refY=\"5\"><image href=\"{u8_}\" width=\"10\" height=\"10\"/></marker><path d=\"M10 10L50 30L20 50\" stroke=\"#000\" marker-mid=\"url(#k)\" marker-end=\"url(#k)\"/>"
        ),
    ];
    let mut reached = 0;
    for doc in &docs {
        for head in [[0u8, 0, 0, 0], [1, 1, 2, 3], [2, 5, 7, 1], [4, 2, 0, 9], [8, 40, 40, 0], [6, 13, 3, 2]] {
            let mut data = head.to_vec();
            data.extend_from_slice(svg(doc).as_bytes());
            let out = crate::fuzzing::render_ops_with(&data, &res);
            assert_eq!(out.check, crate::fuzzing::Check::Ok, "{doc} {head:?}");
            reached += usize::from(out.reached);
        }
    }
    assert!(reached >= 45, "{reached}");
}

/// 広いキャンバスの画像（ラスターのタイルの境目・縁の行の歩み・縦のタイル・左右の反転・最近傍の歩み）、pattern のタイルの中の
/// 3 線形（2 つの段）と最後の段より先、丸めて 0 の画像も、範囲の描画が全体の切り出しと同じで、見積もり ≥ 実際（C7 の 4 回目の
/// レビュー）。
#[test]
fn wide_images_pass_render_checks() {
    let dec = TestPng::new();
    let res = Resources::with_images(&dec);
    let (wide, tall, u64_, u8_) = (url(300, 3), url(3, 300), url(64, 64), url(8, 8));
    let wrap =
        |body: &str| format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"600\" height=\"600\">{body}</svg>");
    let docs = [
        format!(
            "<image href=\"{wide}\" x=\"3.3\" y=\"5.25\" width=\"590\" height=\"30.5\" preserveAspectRatio=\"none\"/><image href=\"{tall}\" x=\"5.25\" y=\"100.7\" width=\"40\" height=\"490\" preserveAspectRatio=\"none\"/>"
        ),
        format!(
            "<g transform=\"translate(596.6 0) scale(-1 1)\"><image href=\"{wide}\" x=\"3.3\" y=\"5\" width=\"590\" height=\"30\" preserveAspectRatio=\"none\"/></g><image href=\"{wide}\" x=\"3.3\" y=\"300.5\" width=\"590.7\" height=\"30\" preserveAspectRatio=\"none\" style=\"image-rendering:pixelated\"/>"
        ),
        format!(
            "<pattern id=\"p\" patternUnits=\"userSpaceOnUse\" width=\"70\" height=\"70\"><image href=\"{u64_}\" x=\"10\" y=\"10\" width=\"64\" height=\"64\" transform=\"rotate(30 30 30) scale(0.8 0.25)\" preserveAspectRatio=\"none\"/><image href=\"{u8_}\" x=\"0.335\" y=\"0.335\" width=\"0.2\" height=\"0.2\" preserveAspectRatio=\"none\"/></pattern><rect width=\"600\" height=\"300\" fill=\"url(#p)\"/><image href=\"{u8_}\" x=\"4.25\" y=\"400\" width=\"0.4\" height=\"10\" preserveAspectRatio=\"none\"/>"
        ),
    ];
    let mut reached = 0;
    for doc in &docs {
        for head in [[0u8, 0, 0, 0], [1, 1, 2, 3], [2, 5, 7, 1], [4, 2, 0, 9], [8, 40, 40, 0], [6, 13, 3, 2]] {
            let mut data = head.to_vec();
            data.extend_from_slice(wrap(doc).as_bytes());
            let out = crate::fuzzing::render_ops_with(&data, &res);
            assert_eq!(out.check, crate::fuzzing::Check::Ok, "{doc} {head:?}");
            reached += usize::from(out.reached);
        }
    }
    assert!(reached >= 15, "{reached}");
    // ラスターのタイルの境目（254・255・508・509）と縁の行をまたぐ範囲が、全体の切り出しとビット単位で同じ
    for doc in &docs[..2] {
        let src = wrap(doc);
        let d = crate::doc::parse(src.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
        let t = d.build(&res, &Never).unwrap();
        let p = t.plan(&crate::plan::RenderOptions::DEFAULT, &Never).unwrap();
        let mut full = vec![0u8; 600 * 600 * 4];
        p.render(&mut PixmapMut::new(&mut full, 600, 600, 600 * 4).unwrap(), &Never).unwrap();
        for (x, y, w, h) in
            [(250u32, 0u32, 10u32, 40u32), (253, 250, 4, 12), (300, 4, 211, 3), (505, 298, 6, 40), (1, 5, 599, 2)]
        {
            let mut part = vec![0u8; (w * h * 4) as usize];
            let rect = crate::render::PixelRect { x, y, width: w, height: h };
            p.render_region(rect, &mut PixmapMut::new(&mut part, w, h, (w * 4) as usize).unwrap(), &Never).unwrap();
            for r in 0..h {
                let a = ((y + r) * 600 + x) as usize * 4;
                let b = (r * w) as usize * 4;
                assert_eq!(&full[a..a + w as usize * 4], &part[b..b + w as usize * 4], "{x} {y} {w} {h} row {r}");
            }
        }
    }
}

/// ファズの画像のデコーダの誤りの道（Invalid・Limit・Unsupported と、α を超える画素の切り詰め）も確かめの終わりまで落ちない。
#[test]
fn fuzz_decoder_paths_are_checked() {
    for mode in 0u8..9 {
        let body = [5u8, 7, mode, 200, 10, 30, 100, 0, 0, 0, 255];
        let href = format!("data:image/x-sumie-fuzz;base64,{}", png_stored::base64(&body));
        let doc = svg(&format!(
            "<image href=\"{href}\" x=\"2\" y=\"3\" width=\"40\" height=\"30\" preserveAspectRatio=\"none\"/>"
        ));
        let mut data = vec![1u8, 2, 3, 4];
        data.extend_from_slice(doc.as_bytes());
        assert_eq!(crate::fuzzing::render_ops(&data).check, crate::fuzzing::Check::Ok, "{mode}");
        assert_eq!(crate::fuzzing::build_ops(doc.as_bytes()).check, crate::fuzzing::Check::Ok, "{mode}");
    }
}

/// 行の多い画像の段 0（写す部分の写しは行ごとに払う）と、全体でない部分の段でも、計画の手間・山・持ち続ける量が見積もりの内
/// （C7 の大きな画像の計測で見つけた）。
#[test]
fn tall_images_fit_plan_estimates() {
    let dec = TestPng::new();
    let res = Resources::with_images(&dec);
    let tall = url(2, 3000);
    for body in [
        format!("<image href=\"{tall}\" width=\"4\" height=\"60\" preserveAspectRatio=\"none\"/>"),
        format!("<image href=\"{tall}\" width=\"4\" height=\"3000\" preserveAspectRatio=\"none\"/>"),
        format!("<image href=\"{tall}\" width=\"20\" height=\"10\" preserveAspectRatio=\"xMidYMid slice\"/>"),
        format!(
            "<g transform=\"rotate(10)\"><image href=\"{tall}\" x=\"20\" width=\"4\" height=\"40\" preserveAspectRatio=\"none\"/></g>"
        ),
    ] {
        let doc = svg(&body);
        let t = build_with(&doc, &res).unwrap();
        let opts = crate::plan::RenderOptions::DEFAULT;
        let e = t.estimate(&opts, &Never).unwrap();
        let mut w = Watch::default();
        let p = t.plan_watch(&opts, crate::plan::Quality::DEFAULT, &Never, &mut w).unwrap();
        assert!(w.work <= e.plan.work, "計画の手間 {} > 見積もり {}: {body}", w.work, e.plan.work);
        assert!(w.peak <= e.plan.peak_bytes, "計画の山 {} > 見積もり {}: {body}", w.peak, e.plan.peak_bytes);
        assert!(p.held_bytes() <= e.plan.result_bytes, "{body}");
    }
}

/// `tests/svg/m3/img-*.svg` を testkit のデコーダで描いて、Chrome（`--disable-gpu`）と照らした画素の値と比べる（1/16 の重みの
/// 境目に乗る列・4/3 倍・細い画像の段・pattern のタイルの中の縮小・読めない大きさの属性・反転の最近傍。C7 の 1 回目のレビュー）。
#[test]
fn images_follow_chrome_at_weight_boundaries() {
    let dec = TestPng::new();
    let res = Resources::with_images(&dec);
    let draw = |name: &str| {
        let path = format!("{}/../../tests/svg/m3/img-{name}.svg", env!("CARGO_MANIFEST_DIR"));
        let src = std::fs::read(&path).unwrap();
        let d = crate::doc::parse(&src, &ParseOptions::DEFAULT, &Never).unwrap();
        let t = d.build(&res, &Never).unwrap();
        let p = t.plan(&crate::plan::RenderOptions::DEFAULT, &Never).unwrap();
        let s = p.pixel_size();
        let mut px = vec![0u8; s.width as usize * s.height as usize * 4];
        let mut out = PixmapMut::new(&mut px, s.width, s.height, s.width as usize * 4).unwrap();
        p.render(&mut out, &Never).unwrap();
        (s.width, px)
    };
    type Points = &'static [((u32, u32), [u8; 4])];
    let cases: &[(&str, Points)] = &[
        (
            "meet-boundary",
            &[((19, 10), [105, 79, 149, 255]), ((19, 20), [154, 255, 100, 255]), ((30, 8), [139, 31, 115, 255])],
        ),
        (
            "scale-4-3",
            &[((17, 10), [171, 159, 83, 255]), ((40, 30), [89, 223, 165, 255]), ((63, 50), [110, 151, 144, 255])],
        ),
        ("thin", &[((2, 3), [163, 128, 91, 255]), ((2, 6), [107, 128, 147, 255]), ((6, 4), [121, 127, 134, 255])]),
        (
            "pattern-down",
            &[((5, 5), [126, 127, 128, 255]), ((40, 30), [118, 127, 136, 255]), ((55, 45), [128, 127, 126, 255])],
        ),
        (
            "auto-attr",
            &[((5, 5), [127, 127, 127, 255]), ((25, 4), [127, 127, 127, 255]), ((8, 25), [146, 255, 109, 255])],
        ),
        (
            "flip-nearest",
            &[((65, 47), [251, 0, 4, 255]), ((65, 37), [192, 0, 63, 255]), ((50, 40), [40, 255, 215, 255])],
        ),
        // C7 の 3 回目のレビュー：段は描く大きさを整数に丸めて選び（32.3 は段 1）、丸めて 0 なら描かない（幅 0.4・高さ 0.45）
        (
            "level-round",
            &[
                ((28, 28), [127, 127, 127, 255]),
                ((109, 46), [127, 127, 127, 255]),
                ((84, 8), [128, 128, 128, 255]),
                ((95, 4), [128, 128, 128, 255]),
            ],
        ),
        // pattern のタイルの中は 2 つの段を混ぜる 3 線形
        (
            "pattern-trilinear",
            &[((6, 47), [184, 184, 184, 255]), ((15, 47), [184, 184, 184, 255]), ((24, 47), [184, 184, 184, 255])],
        ),
        // 広い画像の歩みはラスターのタイル（254）ごとに 127 画素ずつ求め直す
        (
            "wide-step",
            &[((91, 2), [255, 255, 255, 255]), ((383, 20), [15, 15, 15, 255]), ((390, 20), [239, 239, 239, 255])],
        ),
        // 上下の反転は軸ごとの f32 の逆数
        (
            "flip-y",
            &[((50, 17), [149, 240, 81, 255]), ((64, 32), [197, 170, 46, 255]), ((71, 32), [219, 170, 55, 255])],
        ),
        // C7 の 4 回目のレビュー：縁の行は 100 画素ごと（行 5・35）、左右の反転も軸に沿う歩み（行 56・57）
        (
            "wide-edges",
            &[
                ((385, 5), [179, 185, 203, 255]),
                ((229, 35), [180, 171, 178, 255]),
                ((309, 57), [110, 203, 67, 255]),
                ((722, 56), [144, 139, 96, 255]),
            ],
        ),
        // 縦のラスターのタイルも原点を移す
        (
            "tall-tile",
            &[((39, 524), [238, 97, 197, 255]), ((24, 303), [126, 117, 117, 255]), ((31, 303), [114, 131, 140, 255])],
        ),
        // 最近傍の軸に沿う形もタイルごとに 127 画素ずつ歩む
        (
            "wide-nearest",
            &[((499, 15), [141, 124, 230, 255]), ((308, 25), [197, 10, 27, 255]), ((499, 22), [141, 124, 230, 255])],
        ),
        // pattern のタイルの中の 3 線形の倍率は逆の行列の列の長さから
        (
            "pattern-rotated",
            &[((34, 4), [113, 138, 114, 255]), ((104, 4), [113, 138, 114, 255]), ((34, 74), [113, 138, 114, 255])],
        ),
        // C7 の 5 回目のレビュー：縁は 24.8 に丸めて全部覆われた行と列を決める（y = 5.0015 の行 5 は全部覆われた行、
        // scale(100) の x = 0.05 は f32 で 5）。反転と最近傍の縁の行も 100 画素ごと
        (
            "edge-round",
            &[
                ((109, 5), [138, 177, 70, 255]),
                ((211, 45), [95, 129, 167, 255]),
                ((152, 30), [164, 170, 149, 255]),
                ((342, 70), [89, 165, 152, 255]),
                ((308, 120), [212, 70, 189, 255]),
            ],
        ),
        // C7 の 6 回目のレビュー：1 つの行に収まる矩形（高さちょうど 1・0.999）は縁の行と同じ 100 画素ごと、rotate(180) は
        // ちょうどの −1 で軸に沿う歩み
        (
            "edge-round2",
            &[
                ((109, 5), [86, 228, 76, 255]),
                ((404, 5), [183, 197, 106, 255]),
                ((109, 10), [86, 228, 76, 255]),
                ((547, 139), [172, 128, 205, 255]),
            ],
        ),
        // C7 の 7 回目のレビュー：1 つの行の見分けはキャンバスで切った矩形で（行 159・0）、属性の rotate の角度は f32
        // （180.000001 は 180）、CSS の rotate(0.5turn)・rotate:360deg もちょうどの値
        (
            "edge-canvas",
            &[
                ((404, 159), [93, 154, 148, 255]),
                ((404, 0), [173, 170, 86, 255]),
                ((18, 25), [144, 69, 102, 255]),
                ((324, 71), [129, 25, 181, 255]),
                ((313, 96), [190, 130, 93, 255]),
            ],
        ),
        // slice は元の画像の座標で矩形から矩形への行列を作ってから写す部分の左上へ移す
        (
            "slice-align",
            &[((47, 27), [88, 87, 47, 255]), ((11, 27), [171, 67, 68, 255]), ((18, 27), [171, 67, 68, 255])],
        ),
    ];
    for (name, pts) in cases {
        let (w, px) = draw(name);
        for &((x, y), want) in *pts {
            let i = (y * w + x) as usize * 4;
            assert_eq!(&px[i..i + 4], &want, "{name} ({x}, {y})");
        }
    }
}

/// 読まない画像（外を指す・`#` の・href のない）も、width と height があれば群の objectBoundingBox に入る（Chrome と同じ：
/// 青の矩形は外接矩形 60 × 44 の半分で切られ、x 10〜29・y 10〜21 だけが見える。C7 の 2 回目のレビュー）。
#[test]
fn unread_images_count_in_bounding_boxes() {
    let dec = TestPng::new();
    let res = Resources::with_images(&dec);
    for href in [" href=\"nonexistent.png\"", " href=\"#nonexistent\"", "", " href=\"data:,x\""] {
        let src = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"64\" height=\"48\"><rect width=\"100%\" height=\"100%\" \
             fill=\"#7f7f7f\"/><clipPath id=\"c\" clipPathUnits=\"objectBoundingBox\"><rect width=\"0.5\" \
             height=\"0.5\"/></clipPath><g clip-path=\"url(#c)\"><image{href} width=\"60\" height=\"44\"/><rect x=\"10\" \
             y=\"10\" width=\"20\" height=\"20\" fill=\"blue\"/></g></svg>"
        );
        let t = build_with(&src, &res).unwrap();
        let p = t.plan(&crate::plan::RenderOptions::DEFAULT, &Never).unwrap();
        let mut px = vec![0u8; 64 * 48 * 4];
        let mut out = PixmapMut::new(&mut px, 64, 48, 64 * 4).unwrap();
        p.render(&mut out, &Never).unwrap();
        for ((x, y), want) in [
            ((10, 10), [0, 0, 255, 255]),
            ((29, 21), [0, 0, 255, 255]),
            ((30, 21), [127, 127, 127, 255]),
            ((29, 22), [127, 127, 127, 255]),
        ] {
            let i = (y * 64 + x) * 4;
            assert_eq!(&px[i..i + 4], &want, "{href} ({x}, {y})");
        }
        // 読んでいないのでデコーダの識別子は報告に載らない（壊れた data: の画像はデコーダに渡したので載る）
        assert_eq!(t.report().image_decoder().is_some(), href.contains("data:"), "{href}");
    }
}

/// pattern のタイルの中で floor(L) が最後の段より先の極小の画像は段を使わない（段 0。Chrome の (2, 132) は 118・136・130、
/// 最後の段（1 × 1 の平均）なら 127 ほど。タイルの中は Chrome と ±1。C7 の 5 回目のレビュー）。
#[test]
fn tiny_tile_images_beyond_last_level_use_level_zero() {
    let dec = TestPng::new();
    let res = Resources::with_images(&dec);
    let path = format!("{}/../../tests/svg/m3/img-edge-round.svg", env!("CARGO_MANIFEST_DIR"));
    let src = std::fs::read(&path).unwrap();
    let d = crate::doc::parse(&src, &ParseOptions::DEFAULT, &Never).unwrap();
    let t = d.build(&res, &Never).unwrap();
    let p = t.plan(&crate::plan::RenderOptions::DEFAULT, &Never).unwrap();
    let (w, h) = (800u32, 160u32);
    let mut px = vec![0u8; (w * h * 4) as usize];
    p.render(&mut PixmapMut::new(&mut px, w, h, (w * 4) as usize).unwrap(), &Never).unwrap();
    for (x, y) in [(2u32, 132u32), (12, 142), (52, 152)] {
        let i = ((y * w + x) * 4) as usize;
        for (c, want) in px[i..i + 4].iter().zip([118u8, 136, 130, 255]) {
            assert!(c.abs_diff(want) <= 1, "({x}, {y}) {:?}", &px[i..i + 4]);
        }
    }
}

/// キャンバスの辺の上限を上げた 40000 画素の幅でも、全部覆われた列は 32768 で飽和しない（Chrome は 40000 幅でも 33861・35194
/// 列を全部覆われた列の歩みで描く。C7 の 6 回目のレビュー）。
#[test]
fn wide_canvas_spans_do_not_saturate() {
    let dec = TestPng::new();
    let res = Resources::with_images(&dec);
    let u = url(300, 3);
    let src = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"40000\" height=\"8\"><rect width=\"40000\" height=\"8\" \
         fill=\"#808080\"/><image href=\"{u}\" x=\"3.3\" y=\"1\" width=\"39990\" height=\"6\" preserveAspectRatio=\"none\"/></svg>"
    );
    let d = crate::doc::parse(src.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
    let t = d.build(&res, &Never).unwrap();
    let mut o = crate::plan::RenderOptions::DEFAULT;
    o.limits.canvas_side = 40000;
    let p = t.plan(&o, &Never).unwrap();
    let w = 40000u32;
    let mut px = vec![0u8; (w * 8 * 4) as usize];
    p.render(&mut PixmapMut::new(&mut px, w, 8, (w * 4) as usize).unwrap(), &Never).unwrap();
    for ((x, y), want) in [
        ((35194u32, 1u32), [32u8, 143, 222, 255]),
        ((35194, 2), [67, 143, 187, 255]),
        ((33861, 3), [144, 0, 110, 255]),
        ((1000, 3), [122, 0, 132, 255]),
    ] {
        let i = ((y * w + x) * 4) as usize;
        assert_eq!(&px[i..i + 4], &want, "({x}, {y})");
    }
}

/// 壊れた画像の要素が多くても見積もり ≥ 実際（警告の写しと並べ直し・位置の置き場・壊れた data: の URL の読み。ADR-180 (5)）。
#[test]
fn many_broken_images_fit_build_estimates() {
    let dec = TestPng::new();
    let res = Resources::with_images(&dec);
    let u = url(3, 3);
    let mut body = String::from("<foo/>");
    for i in 0..600 {
        match i % 6 {
            0 => body.push_str(&format!(
                "<image href=\"data:image/png;base64,{}Q\" width=\"2\" height=\"2\"/>",
                "A".repeat(i)
            )),
            1 => body.push_str("<image href=\"#a\" width=\"2\" height=\"2\"/>"),
            2 => body.push_str(&format!("<image href=\"data:image/x-bad-decode,{i}\" width=\"2\" height=\"2\"/>")),
            3 => body.push_str("<image href=\"data:image/x-zero,x\" width=\"2\" height=\"2\"/>"),
            4 => body.push_str(&format!("<image href=\"{u}\" x=\"{}\" width=\"2\" height=\"2\"/><bar/>", i % 50)),
            _ => body.push_str("<image href=\"data:,\" width=\"2\" height=\"2\"/>"),
        }
    }
    let src = svg(&body);
    let t = build_with(&src, &res).unwrap();
    assert_eq!(t.report().warnings().filter(|w| w.kind == WarningKind::BrokenImage).count(), 500);
    // 位置の順（知らない要素の警告と混ざる）
    let pos: Vec<u64> = t.report().warnings().map(|w| w.position.unwrap()).collect();
    assert!(pos.windows(2).all(|w| w[0] <= w[1]));
    // `#` の画像だけならデコーダがなくても見積もりの内
    let only = svg(&"<image href=\"#a\" width=\"2\" height=\"2\"/>".repeat(400));
    let t = build_with(&only, &Resources::NONE).unwrap();
    assert_eq!(t.report().warnings().count(), 400);
}

/// `decode` で壊れていると言われた画像（大きさは読める）は描かないが、width・height の auto を画像の大きさにした表示の領域を
/// 外接矩形に入れる。大きさの分からない壊れた画像の auto は入れない（Chrome の画素。`tests/svg/m3/img-broken-auto.svg`。
/// ADR-181 (1)）。
#[test]
fn broken_images_with_known_size_count_in_bounding_boxes() {
    let dec = TestPng::new();
    let res = Resources::with_images(&dec);
    let path = format!("{}/../../tests/svg/m3/img-broken-auto.svg", env!("CARGO_MANIFEST_DIR"));
    let src = std::fs::read_to_string(&path).unwrap();
    let t = build_with(&src, &res).unwrap();
    assert_eq!(t.report().warnings().filter(|w| w.kind == WarningKind::BrokenImage).count(), 4);
    let p = t.plan(&crate::plan::RenderOptions::DEFAULT, &Never).unwrap();
    let (w, h) = (96usize, 128usize);
    let mut px = vec![0u8; w * h * 4];
    p.render(&mut PixmapMut::new(&mut px, w as u32, h as u32, w * 4).unwrap(), &Never).unwrap();
    let (blue, gray) = ([0, 0, 255, 255], [127, 127, 127, 255]);
    for ((x, y), want) in [
        ((34, 10), blue),
        ((35, 10), gray),
        ((26, 40), blue),
        ((27, 40), [63, 63, 191, 255]),
        ((28, 40), gray),
        ((39, 70), blue),
        ((40, 70), gray),
        ((19, 100), blue),
        ((20, 100), gray),
    ] {
        let i = (y * w + x) * 4;
        assert_eq!(&px[i..i + 4], &want, "({x}, {y})");
    }
}

/// 木を作る（見積もり ≥ 実際を確かめる。M4 の単位 C3）。
fn build_filters_with(src: &str, res: &Resources<'_>) -> crate::tree::Tree {
    let d = crate::doc::parse(src.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
    let e = d.estimate_build(res, &Never).unwrap_or_else(|e| panic!("{e:?}: {src}"));
    let b = crate::budget::Budget::new(crate::error::Stage::Build, u64::MAX, u64::MAX, &Never);
    let t = crate::tree::build::build_tree(&d, res, &b).unwrap_or_else(|e| panic!("{e:?}: {src}"));
    let w = Watch::of(&b);
    assert!(w.work <= e.work, "手間の見積もり {} < 実際 {}: {src}", e.work, w.work);
    assert!(w.peak <= e.peak_bytes, "確保の見積もり {} < 実際 {}: {src}", e.peak_bytes, w.peak);
    assert!(w.max_spend < crate::budget::CANCEL_INTERVAL);
    assert!(t.held_bytes() <= e.result_bytes, "結果の見積もり {} < 実際 {}", e.result_bytes, t.held_bytes());
    t
}

/// feImage の (data: の画像の大きさ, preserveAspectRatio の揃え方と slice)。
type FeImage = (Option<(u32, u32)>, [u8; 2]);

/// 木の feImage の並び（文書の順）。
fn fe_images(t: &crate::tree::Tree) -> Vec<FeImage> {
    t.prims
        .as_slice()
        .iter()
        .filter(|p| p.kind == crate::tree::filter::P_IMAGE)
        .map(|p| {
            let size = (p.raster != crate::xml::NONE).then(|| {
                let r = t.images.as_slice()[p.raster as usize];
                (r.w, r.h)
            });
            (size, [p.modes[0], p.modes[1]])
        })
        .collect()
}

/// `body` の filter `#f` を使う rect を足した文書。
fn filtered(filter: &str) -> String {
    svg(&format!("<filter id=\"f\">{filter}</filter><rect width=\"9\" height=\"9\" filter=\"url(#f)\"/>"))
}

/// M4 の単位 C3：feImage の data: のラスターの画像は `<image>` と同じく呼び手のデコーダで木を作る段の初めに読み、プリミティブが
/// 画像の番号を持つ（同じ値の `<image>` と 1 度だけ読む）。デコーダがなければ断り、描く木に入らない filter の中の画像は数えない。
/// `#` の参照は要素への辺（画像の一覧に入らない）。ADR-197 (1)。
#[test]
fn feimage_data_images_are_decoded() {
    let dec = TestPng::new();
    let res = Resources::with_images(&dec);
    let u = url(3, 2);
    let def = [5u8, 0];
    // href・xlink:href（href が勝つ）
    for fe in [
        format!("<feImage href=\"{u}\"/>"),
        format!("<feImage xmlns:xlink=\"http://www.w3.org/1999/xlink\" xlink:href=\"{u}\"/>"),
        format!("<feImage xmlns:xlink=\"http://www.w3.org/1999/xlink\" href=\"{u}\" xlink:href=\"#nope\"/>"),
    ] {
        let src = filtered(&fe);
        let d = crate::doc::parse(src.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
        assert_eq!(d.images.len(), 1, "{fe}");
        assert!(matches!(
            d.estimate_build(&Resources::NONE, &Never),
            Err(Error::Unsupported(u)) if u.feature == Feature::Image
        ));
        let t = build_filters_with(&src, &res);
        assert_eq!(fe_images(&t), vec![(Some((3, 2)), def)], "{fe}");
        assert_eq!(t.report().image_decoder(), Some(png_stored::ID));
        assert_eq!(t.report().warnings().count(), 0);
        // feImage の filter を描く（M4 の単位 E1c）
        assert!(d.build(&res, &Never).is_ok(), "{fe}");
    }
    // 同じ値の `<image>` と 1 度だけ読み、同じ画像の番号を使う
    dec.calls.store(0, std::sync::atomic::Ordering::Relaxed);
    let src = svg(&format!(
        "<image href=\"{u}\" width=\"3\" height=\"2\"/><filter id=\"f\"><feImage href=\"{u}\"/><feImage href=\"{}\"/></filter>\
         <rect width=\"9\" height=\"9\" filter=\"url(#f)\"/>",
        url(1, 4)
    ));
    let t = build_filters_with(&src, &res);
    assert_eq!(t.images.len(), 2);
    assert_eq!(fe_images(&t), vec![(Some((3, 2)), def), (Some((1, 4)), def)]);
    assert_eq!(t.prims.as_slice()[0].raster, 0);
    assert_eq!(dec.calls.load(std::sync::atomic::Ordering::Relaxed), 2);
    // `#` の参照・href のない・空の feImage は画像の一覧に入らず、デコーダが要らない
    for fe in ["<feImage href=\"#t\"/>", "<feImage/>", "<feImage href=\"\"/>", "<feImage href=\" \"/>"] {
        let src = svg(&format!(
            "<rect id=\"t\" width=\"2\" height=\"2\"/><filter id=\"f\">{fe}</filter><rect width=\"9\" height=\"9\" filter=\"url(#f)\"/>"
        ));
        let d = crate::doc::parse(src.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
        assert!(d.images.is_empty(), "{fe}");
        let t = build_filters_with(&src, &Resources::NONE);
        assert_eq!(fe_images(&t), vec![(None, def)], "{fe}");
        assert_eq!(t.report().image_decoder(), None);
    }
    // 描く木に入らない filter（参照されない・display: none の要素だけが使う・clipPath の子だけが使う）の中の画像は数えない
    for body in [
        format!("<filter id=\"f\"><feImage href=\"{u}\"/></filter>"),
        format!("<filter id=\"f\"><feImage href=\"{u}\"/></filter><rect filter=\"url(#f)\" display=\"none\"/>"),
        format!(
            "<filter id=\"f\"><feImage href=\"{u}\"/></filter><clipPath id=\"c\"><rect width=\"5\" height=\"5\" filter=\"url(#f)\"/></clipPath><rect width=\"5\" height=\"5\" clip-path=\"url(#c)\"/>"
        ),
    ] {
        let src = svg(&body);
        let d = crate::doc::parse(src.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
        assert!(d.images.is_empty(), "{body}");
        assert!(!d.needs().raster_images, "{body}");
        let t = build_filters_with(&src, &Resources::NONE);
        assert!(fe_images(&t).iter().all(|x| x.0.is_none()), "{body}");
    }
    // 参照の辺で入った入れ物（use の参照先の symbol・pattern・mask・marker・feImage の参照先）の中の filter の画像は数える
    for body in [
        "<symbol id=\"s\"><rect width=\"5\" height=\"5\" filter=\"url(#f)\"/></symbol><use href=\"#s\"/>",
        "<pattern id=\"p\" width=\"5\" height=\"5\"><rect width=\"5\" height=\"5\" filter=\"url(#f)\"/></pattern><rect width=\"5\" height=\"5\" fill=\"url(#p)\"/>",
        "<mask id=\"m\"><rect width=\"5\" height=\"5\" filter=\"url(#f)\"/></mask><rect width=\"5\" height=\"5\" mask=\"url(#m)\"/>",
        "<marker id=\"k\"><rect width=\"5\" height=\"5\" filter=\"url(#f)\"/></marker><path d=\"M0 0L5 5\" marker-end=\"url(#k)\"/>",
        "<defs><rect id=\"t\" width=\"5\" height=\"5\" filter=\"url(#f)\"/></defs><filter id=\"g\"><feImage href=\"#t\"/></filter><rect width=\"5\" height=\"5\" filter=\"url(#g)\"/>",
    ] {
        let src = svg(&format!("<filter id=\"f\"><feImage href=\"{u}\"/></filter>{body}"));
        let d = crate::doc::parse(src.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
        assert_eq!(d.images.len(), 1, "{body}");
        let t = build_filters_with(&src, &res);
        assert!(fe_images(&t).contains(&(Some((3, 2)), def)), "{body}");
    }
}

/// M4 の単位 C3：feImage の preserveAspectRatio は `<image>` と同じ読み方（読めない値は既定の xMidYMid meet。Chrome の照らし）。
#[test]
fn feimage_aspect_ratio() {
    let dec = TestPng::new();
    let res = Resources::with_images(&dec);
    let u = url(2, 1);
    for (par, want) in [
        (None, [5u8, 0]),
        (Some("none"), [0, 0]),
        (Some("xMinYMin"), [1, 0]),
        (Some("xMaxYMax meet"), [9, 0]),
        (Some("xMidYMid slice"), [5, 1]),
        (Some(" xMinYMax  slice "), [7, 1]),
        (Some("bogus"), [5, 0]),
        (Some("xMinYMin bogus"), [5, 0]),
        (Some("XMINYMIN"), [5, 0]),
        (Some("defer xMinYMin"), [5, 0]),
    ] {
        let attr = par.map_or(String::new(), |p| format!(" preserveAspectRatio=\"{p}\""));
        let t = build_filters_with(&filtered(&format!("<feImage href=\"{u}\"{attr}/>")), &res);
        assert_eq!(fe_images(&t), vec![(Some((2, 1)), want)], "{par:?}");
        // 要素の参照の feImage も読む（使うかは描く段が決める）
        let t = build_filters_with(&filtered(&format!("<feImage href=\"#nope\"{attr}/>")), &res);
        assert_eq!(fe_images(&t), vec![(None, want)], "{par:?}");
    }
}

/// M4 の単位 C3：壊れた feImage の画像は透明（画像の番号なし）で、`<image>` と同じく要素ごとに警告を載せる。外を指す href は
/// 描かずに読まなかった参照に載せ（デコーダがなければ断る：FR-IMG-01）、SVG の画像は `Unsupported`（`NestedSvg`）。
#[test]
fn broken_and_external_feimage_images() {
    let dec = TestPng::new();
    let res = Resources::with_images(&dec);
    for (href, called) in [
        ("data:image/png;base64,Q", false),
        ("data:image/png;base64,AAAA", true),
        ("data:image/x-zero,x", true),
        ("data:image/x-bad-decode,x", true),
    ] {
        let src = filtered(&format!("<feImage href=\"{href}\"/>"));
        let t = build_filters_with(&src, &res);
        assert_eq!(fe_images(&t), vec![(None, [5, 0])], "{href}");
        let pos = src.find("<feImage").unwrap() as u64;
        assert_eq!(warnings(&t), vec![(WarningKind::BrokenImage, Some(pos))], "{href}");
        assert_eq!(t.report().image_decoder().is_some(), called, "{href}");
    }
    // 外を指す href（デコーダがあれば読まなかった参照。なければ断る）
    for href in ["a.png", "http://example.com/a.jpg", " b.webp#x "] {
        let src = filtered(&format!("<feImage href=\"{href}\"/>"));
        let d = crate::doc::parse(src.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
        assert!(d.images.is_empty());
        assert!(matches!(
            d.estimate_build(&Resources::NONE, &Never),
            Err(Error::Unsupported(u)) if u.feature == Feature::Image
        ));
        let t = build_filters_with(&src, &res);
        assert_eq!(fe_images(&t), vec![(None, [5, 0])], "{href}");
        assert_eq!(t.report().image_decoder(), None);
        let pos = src.find("<feImage").unwrap() as u64;
        let unread: Vec<_> = t.report().unread_refs().map(|u| (u.href.to_vec(), u.position)).collect();
        assert_eq!(unread, vec![(href.as_bytes().to_vec(), pos)], "{href}");
    }
    // 参照されない filter の中の外を指す href も読まなかった参照に載せる（`<image>` と同じ。断らない）
    let src = svg("<filter id=\"f\"><feImage href=\"a.png\"/></filter>");
    let t = build_with(&src, &Resources::NONE).unwrap();
    assert_eq!(t.report().unread_refs().count(), 1);
    // SVG の画像（data: と外の .svg）は `Unsupported`（`NestedSvg`）。FR-IMG-03 まで
    for href in ["data:image/svg+xml;utf8,&lt;svg/&gt;", "x.svg#t", "y.SVGZ"] {
        let src = filtered(&format!("<feImage href=\"{href}\"/>"));
        let d = crate::doc::parse(src.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
        for r in [Resources::NONE, Resources::with_images(&dec)] {
            assert!(
                matches!(d.estimate_build(&r, &Never), Err(Error::Unsupported(u)) if u.feature == Feature::NestedSvg),
                "{href}"
            );
        }
    }
}

/// M4 の単位 C3：ファズの種（feImage の data: の画像・壊れた画像・外の href・preserveAspectRatio）が木を作り、ファズの道も通る。
#[test]
fn feimage_data_fuzz_seed_builds() {
    let src = include_str!("../../../../../fuzz/seeds/tree/filter-feimage-data");
    let t = build_filters_with(src, &crate::fuzzing::fuzz_resources());
    let got = fe_images(&t);
    assert_eq!(got.len(), 5);
    assert_eq!(got.iter().filter(|x| x.0.is_some()).count(), 2);
    assert_eq!(&got.iter().map(|x| x.1).collect::<Vec<_>>(), &[[7u8, 1], [0, 0], [5, 0], [5, 0], [6, 0]]);
    assert_eq!(t.report().unread_refs().count(), 1);
    assert_eq!(t.report().warnings().filter(|w| w.kind == WarningKind::BrokenImage).count(), 1);
    assert_eq!(crate::fuzzing::build_ops(src.as_bytes()).check, crate::fuzzing::Check::Ok);
}

/// M4 の単位 C3 の 1 回目のレビュー：filter の直下の feImage には自分の条件と display が効かない（Chrome は display: none・
/// 条件が偽の feImage の画像も要素の参照も描く。gen2 の照らし）。filter の直下でない feImage（use で指したもの）と、use で
/// 指した filter の中は描かないので数えない。href が `#` なら xlink:href の画像を使わない（Chrome と同じ）。
#[test]
fn hidden_feimages_still_count() {
    let dec = TestPng::new();
    let res = Resources::with_images(&dec);
    let u = url(3, 2);
    for attr in [
        "display=\"none\"",
        "style=\"display:none\"",
        "systemLanguage=\"zz\"",
        "requiredExtensions=\"x\"",
        "visibility=\"hidden\"",
    ] {
        let src = filtered(&format!("<feImage {attr} href=\"{u}\"/>"));
        let d = crate::doc::parse(src.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
        assert_eq!(d.images.len(), 1, "{attr}");
        assert!(matches!(
            d.estimate_build(&Resources::NONE, &Never),
            Err(Error::Unsupported(u)) if u.feature == Feature::Image
        ));
        let t = build_filters_with(&src, &res);
        assert_eq!(fe_images(&t), vec![(Some((3, 2)), [5, 0])], "{attr}");
        // 要素の参照の先（defs の中の画像）も数える（C2 の型紙が画像を描く）
        let src = svg(&format!(
            "<defs><g id=\"t\"><image href=\"{u}\" width=\"3\" height=\"2\"/></g></defs><filter id=\"f\"><feImage {attr} href=\"#t\"/></filter><rect width=\"9\" height=\"9\" filter=\"url(#f)\"/>"
        ));
        let d = crate::doc::parse(src.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
        assert_eq!(d.images.len(), 1, "{attr}");
        let t = build_filters_with(&src, &res);
        assert_eq!(t.images.len(), 1);
        assert!(t.nodes.as_slice().iter().any(|n| n.owner != 0), "{attr}");
    }
    // filter の直下でない feImage・use で指した filter の中の画像は数えず、デコーダが要らない
    for body in [
        format!("<defs><filter id=\"f\"><feImage id=\"fe\" href=\"{u}\"/></filter></defs><use href=\"#fe\"/>"),
        format!("<defs><filter id=\"f\"><feImage href=\"{u}\"/></filter></defs><use href=\"#f\"/>"),
        format!(
            "<defs><image id=\"i\" href=\"{u}\"/><filter id=\"f\"><feImage id=\"fe\" href=\"#i\"/></filter></defs><use href=\"#fe\"/>"
        ),
    ] {
        let src = svg(&body);
        let d = crate::doc::parse(src.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
        assert!(d.images.is_empty(), "{body}");
        assert!(!d.needs().raster_images, "{body}");
        let t = build_with(&src, &Resources::NONE).unwrap();
        assert_eq!(t.report().image_decoder(), None);
    }
    // href が `#` なら、引けなくても xlink:href の画像を使わない
    let src =
        filtered(&format!("<feImage xmlns:xlink=\"http://www.w3.org/1999/xlink\" href=\"#nope\" xlink:href=\"{u}\"/>"));
    let d = crate::doc::parse(src.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
    assert!(d.images.is_empty());
    assert!(!d.needs().raster_images);
    let t = build_filters_with(&src, &Resources::NONE);
    assert_eq!(fe_images(&t), vec![(None, [5, 0])]);
}
