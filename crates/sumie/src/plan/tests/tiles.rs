//! pattern のタイルを計画の段で描く手間：見積もり（[`Totals::tile_work`]）と、`render_tiles` の実際の払いを直に比べる（計画の
//! 全体で比べると、ほかの項の余裕に隠れる）。中身を描くのは、使う所が格子の端をまたいでも 1 度（ADR-218）。

use super::*;

/// 試しの画像（ファズのデコーダで読む 5 × 4）。
const IMG: &str = "data:image/x-sumie-fuzz;base64,BQQAyCge/wrcHsgAAFp4+vr6/w==";

/// 幅 8 × 高さ 40 のタイルの中身（名前・中身・型紙の外に置くもの）。
fn contents() -> Vec<(&'static str, String, &'static str)> {
    let zig = |n: u32| {
        let mut d = String::from("M0 0");
        for i in 1..n {
            d += &format!(" L{:.2} {}", f64::from(i * 7 % 11) * 8.0 / 11.0, if i % 2 == 1 { 40 } else { 0 });
        }
        d
    };
    let (z6, z24) = (zig(6), zig(24));
    let path = format!("<path d=\"{z24}\"/>");
    let group = |n: usize| format!("{}{path}{}", "<g opacity=\".9\">".repeat(n), "</g>".repeat(n));
    vec![
        ("塗り", format!("<path d=\"{z6}\"/>"), ""),
        ("塗り 24", path.clone(), ""),
        ("偶奇", format!("<path d=\"{z24}\" fill-rule=\"evenodd\"/>"), ""),
        ("線", format!("<path d=\"{z24}\" fill=\"none\" stroke=\"#08f\" stroke-width=\"2\"/>"), ""),
        ("細い線", format!("<path d=\"{z24}\" fill=\"none\" stroke=\"#08f\" stroke-width=\".5\"/>"), ""),
        (
            "破線",
            format!("<path d=\"{z6}\" fill=\"none\" stroke=\"#08f\" stroke-width=\"2\" stroke-dasharray=\"3 1\"/>"),
            "",
        ),
        (
            "グラデーション",
            format!("<path d=\"{z24}\" fill=\"url(#lg)\"/>"),
            "<linearGradient id=\"lg\"><stop stop-color=\"#f00\"/><stop offset=\"1\"/></linearGradient>",
        ),
        ("群", group(1), ""),
        ("群の入れ子", group(40), ""),
        (
            "clip",
            format!("<g clip-path=\"url(#c)\">{path}</g>"),
            "<clipPath id=\"c\"><path d=\"M0 0 L8 5 L1 40 Z\"/><path d=\"M8 40 L7 0 L3 40 Z\"/></clipPath>",
        ),
        (
            "mask",
            format!("<g mask=\"url(#m)\">{path}</g>"),
            "<mask id=\"m\"><path d=\"M0 0 L8 5 L1 40 Z\" fill=\"#fff\"/></mask>",
        ),
        (
            "marker",
            format!("<path d=\"{z6}\" marker-mid=\"url(#k)\" marker-end=\"url(#k)\"/>"),
            "<marker id=\"k\" markerWidth=\"9\" markerHeight=\"9\" overflow=\"visible\"><path d=\"M0 0 L5 9 L2 0 Z\"/></marker>",
        ),
        (
            "内の pattern",
            "<rect width=\"8\" height=\"40\" fill=\"url(#q)\"/>".into(),
            "<pattern id=\"q\" x=\"2\" y=\"3\" width=\"5\" height=\"9\" patternUnits=\"userSpaceOnUse\"><path d=\"M0 0 L4 9 L1 0 L5 9 L2 0\"/></pattern>",
        ),
        (
            "ぼかし",
            format!("<g filter=\"url(#b)\">{path}</g>"),
            "<filter id=\"b\" x=\"-1\" y=\"-1\" width=\"3\" height=\"3\"><feGaussianBlur stdDeviation=\"3\"/></filter>",
        ),
        ("回した中身", format!("<g transform=\"rotate(20)\">{path}</g>"), ""),
        ("画像", format!("<image width=\"8\" height=\"40\" preserveAspectRatio=\"none\" href=\"{IMG}\"/>"), ""),
        (
            "filter の連鎖",
            format!("<g filter=\"url(#n)\">{path}</g>"),
            "<filter id=\"n\" x=\"-1\" y=\"-1\" width=\"3\" height=\"3\"><feGaussianBlur stdDeviation=\"2 0\"/><feOffset dx=\"1.5\" result=\"o\"/><feMorphology operator=\"dilate\" radius=\"1\"/><feComposite in2=\"o\" operator=\"xor\"/><feDropShadow stdDeviation=\"1\"/></filter>",
        ),
        (
            "feImage・feTile",
            format!("<g filter=\"url(#t)\">{path}</g>"),
            "<filter id=\"t\"><feImage href=\"#s\" x=\"0\" y=\"0\" width=\"3\" height=\"7\"/><feTile/><feBlend in2=\"SourceGraphic\"/></filter><path id=\"s\" d=\"M0 0 L3 7 L1 0 Z\"/>",
        ),
        (
            "feTurbulence",
            format!("<g filter=\"url(#r)\">{path}</g>"),
            "<filter id=\"r\"><feTurbulence baseFrequency=\".2\" numOctaves=\"3\"/><feComposite in2=\"SourceGraphic\" operator=\"in\"/></filter>",
        ),
    ]
}

/// 使う矩形（x・y・幅・高さ）。タイルは原点から 8 × 40 ごと。
const USES: [(&str, [f64; 4]); 9] = [
    ("内", [2.0, 5.0, 3.0, 20.0]),
    ("横にまたぐ", [6.0, 5.0, 4.0, 20.0]),
    ("横に端の 1 列ずつ", [7.0, 0.0, 2.0, 40.0]),
    ("縦にまたぐ", [2.0, 30.0, 3.0, 20.0]),
    ("両方にまたぐ", [6.0, 30.0, 4.0, 20.0]),
    ("左の端", [0.0, 0.0, 2.0, 40.0]),
    ("行の全体で横にまたぐ", [6.0, 5.0, 4.0, 60.0]),
    ("列の全体で縦にまたぐ", [2.0, 30.0, 20.0, 20.0]),
    ("全体", [0.0, 0.0, 60.0, 90.0]),
];

/// `src` のタイルを描く手間の（実際・見積もり）と、最初のタイルの窓が格子の一部か（横・縦）。
fn tile_cost(src: &str) -> (u64, u64, [bool; 2]) {
    let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
    let t = d.build(&crate::fuzzing::fuzz_resources(), &Never).unwrap();
    let (opts, q) = (RenderOptions::DEFAULT, Quality::DEFAULT);
    let (_, px, tot) = t.estimate_with(&opts, q, &Never).unwrap();
    let open = || Budget::new(Stage::Plan, u64::MAX, u64::MAX, &Never);
    let (pb, tb) = (open(), open());
    let mut plan = t.plan_in(&pb, px, &Area::canvas(px), tot, &opts, q).unwrap();
    crate::render::render_tiles(&mut plan, &tb).unwrap();
    let tiles = plan.tiles.as_slice();
    // 画素の置き場を取って 0 で埋める分と、タイルごとの歩み（どちらも計画の全体の項で数える）
    let head = cost::fill(tiles.iter().map(tile::PlanTile::bytes).sum())
        + tiles.len() as u64 * cost::OP_STEP * 8
        + cost::ALLOC_STEP * 4;
    let part = tiles.first().map_or([false; 2], |t| [t.win[1] < t.w, t.win[3] < t.h]);
    (tb.work(), tot.tile_work + head, part)
}

/// タイルを描く手間は、どの中身・どの窓でも見積もりの内（S4 の 1 回目のレビューの重大：端で切って描き直す分を filter の中だけ
/// 数えていて、横にまたぐ所の塗りで見積もりが通ったのに計画を断った）。格子の全体を使うなら、見積もりは中身を 1 度描く分で、
/// 実際に近い（2 回目のレビューの重大：窓が全体でも描き直しを 4 度と数え、描ける文書を断った。破線は線の見積もり自身が大きい
/// ので比べない）。
#[test]
fn drawing_tiles_fits_the_estimate() {
    let mut parts = [0u32; 2];
    let mut bad = Vec::new();
    for (name, body, defs) in contents() {
        for (u, [x, y, w, h]) in USES {
            for scale in [1.0, 2.5] {
                let src = format!(
                    "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"200\" height=\"250\">{defs}<pattern id=\"p\" width=\"8\" height=\"40\" patternUnits=\"userSpaceOnUse\">{body}</pattern><rect x=\"{x}\" y=\"{y}\" width=\"{w}\" height=\"{h}\" fill=\"url(#p)\" transform=\"scale({scale})\"/></svg>"
                );
                let (got, est, part) = tile_cost(&src);
                for (n, p) in parts.iter_mut().zip(part) {
                    *n += u32::from(p);
                }
                if got > est || u == "全体" && name != "破線" && est > got * 5 / 2 {
                    bad.push(format!("{name}・{u}・{scale} 倍：実際 {got}・見積もり {est}"));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{} 件\n{}", bad.len(), bad.join("\n"));
    assert_eq!(parts, [contents().len() as u32 * 4; 2], "窓が横・縦に格子の一部の形の数");
}

/// 見積もりが通ったら計画を断らない：中身がタイルの幅いっぱいで、窓が横にまたぐ塗り・深い群の入れ子（計画の全体で断った形）。
#[test]
fn wrapped_tiles_are_not_refused() {
    let zig = "<path d=\"M0 0 L5.09 40 L2.18 0 L7.27 40 L4.36 0 L1.45 40\"/>".to_string();
    let deep =
        format!("{}<path d=\"M0 0 L4 0 L4 400 L0 400 Z\"/>{}", "<g opacity=\".99\">".repeat(990), "</g>".repeat(990));
    for (body, pw, ph, w) in [(zig, 8, 40, "2"), (deep, 4, 400, ".5")] {
        let src = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"100\" height=\"400\"><pattern id=\"p\" width=\"{pw}\" height=\"{ph}\" patternUnits=\"userSpaceOnUse\">{body}</pattern><rect width=\"{w}\" height=\"{ph}\" fill=\"url(#p)\"/></svg>"
        );
        let mut data = vec![0u8; 4];
        data.extend_from_slice(src.as_bytes());
        let o = crate::fuzzing::render_ops_limited(
            &data,
            &crate::Resources::NONE,
            &crate::Limits::DEFAULT,
            &RenderLimits::DEFAULT,
        );
        assert_eq!(o.check, crate::fuzzing::Check::Ok, "{pw} × {ph}");
    }
}

/// 参照を 1 つ足して窓が全体になっても、元の図形の絵は変わらない（巨大な原点でも。S4 の 3 回目のレビューの重大の再現）。
#[test]
fn another_use_does_not_change_the_pixels() {
    let mut painted = 0;
    for (x, y) in [("3", "5"), ("1.1e17", "110000000000000320"), ("-1.1e17", "5"), ("9007199254740992", "4e15")] {
        let draw = |more: &str| {
            let src = format!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"80\" height=\"80\"><pattern id=\"p\" x=\"{x}\" y=\"{y}\" width=\"40\" height=\"40\" patternUnits=\"userSpaceOnUse\" viewBox=\"0 0 40 40\"><rect width=\"40\" height=\"40\" fill=\"#08f\"/></pattern><rect x=\"10\" y=\"12\" width=\"9\" height=\"8\" fill=\"url(#p)\"/>{more}</svg>"
            );
            let (px, w, _) = super::filter_image::draw(&src);
            let row = |y: usize| px[(y * w as usize + 10) * 4..][..9 * 4].to_vec();
            (12..20).flat_map(row).collect::<Vec<u8>>()
        };
        let one = draw("");
        assert_eq!(one, draw("<rect x=\"50\" y=\"50\" width=\"30\" height=\"30\" fill=\"url(#p)\"/>"), "{x}・{y}");
        painted += one.chunks(4).filter(|p| p[3] != 0).count();
    }
    assert_eq!(painted, 4 * 72, "塗られた画素");
}

/// 遠い原点の pattern も、使う区間が格子の端をまたがなければ、窓はその区間だけ（格子の座標が 2⁵² 未満のとき）：巨大な格子の縞
/// 1 枚と、2048² の格子の 70 枚を、既定の上限で描ける（S4 の 4 回目のレビュー：しきいが低すぎて、描けていた文書を断った）。
#[test]
fn far_tiles_keep_their_window() {
    let stripe = "<pattern id=\"p\" x=\"-562949947000000\" width=\"13000000\" height=\".1\" patternUnits=\"userSpaceOnUse\"><rect width=\"13000000\" height=\".1\" fill=\"#08f\"/></pattern><rect x=\"10\" y=\"2\" width=\"20\" height=\"3\" fill=\"url(#p)\"/>";
    let many = |at: i64| {
        let one = |i: i64| {
            format!(
                "<pattern id=\"p{i}\" x=\"{at}\" y=\"{at}\" width=\"2048\" height=\"2048\" patternUnits=\"userSpaceOnUse\"><rect width=\"2048\" height=\"2048\" fill=\"#08f\"/></pattern><rect x=\"{}\" y=\"{}\" width=\"9\" height=\"9\" fill=\"url(#p{i})\"/>",
                i % 10 * 10,
                i / 10 * 10
            )
        };
        (0..70).map(one).collect::<String>()
    };
    // 端から 1,000 画素の所を使う（2048 の倍数 − 1000）
    let (near, far) = (many(-1000), many(-(1i64 << 49) - 1000));
    for (name, body, painted) in [("縞", stripe, 60), ("近い 70 枚", &near, 70 * 81), ("遠い 70 枚", &far, 70 * 81)]
    {
        let src = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"100\" height=\"100\">{body}</svg>");
        let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
        let e = d.build(&crate::Resources::NONE, &Never).unwrap().estimate(&RenderOptions::DEFAULT, &Never);
        let e = e.unwrap_or_else(|e| panic!("{name}：{e:?}"));
        assert!(e.plan.peak_bytes < 1 << 20, "{name}：計画の山 {}", e.plan.peak_bytes);
        let (px, _, _) = super::filter_image::draw(&src);
        assert_eq!(px.chunks(4).filter(|p| p[3] != 0).count(), painted, "{name}");
    }
}

/// 図形いっぱいの pattern（窓が格子の全体）を既定の上限で描ける：写真 1 枚ずつの pattern を 8 枚（1440 × 900 を 2 倍で。
/// S4 の 2 回目のレビューの重大）と、辺の多い図 1 枚の pattern（中身を 4 度と数えると、辺の分で上限を超える）。
#[test]
fn whole_tiles_pass_the_default_limits() {
    /// 1600 × 1000 の画像（画素は書かない）。
    struct Photo;
    impl crate::ImageDecoder for Photo {
        fn id(&self) -> &str {
            "photo/1"
        }
        fn size(&self, _: &str, _: &[u8]) -> Result<crate::PixelSize, crate::ImageError> {
            Ok(crate::PixelSize { width: 1600, height: 1000 })
        }
        fn decode(&self, _: &str, _: &[u8], _: &mut PixmapMut<'_>) -> Result<(), crate::ImageError> {
            Ok(())
        }
    }
    let mut photos = String::new();
    for i in 0..8 {
        photos += &format!(
            "<pattern id=\"p{i}\" patternContentUnits=\"objectBoundingBox\" width=\"1\" height=\"1\"><image width=\"1600\" height=\"1000\" transform=\"scale(.000625 .001)\" href=\"data:image/png;base64,AAA{i}\"/></pattern><rect y=\"{}\" width=\"1440\" height=\"900\" fill=\"url(#p{i})\"/>",
            i * 900
        );
    }
    let mut r = sumie_testkit::chacha::ChaCha::from_u64(4);
    let mut detail =
        "<pattern id=\"p\" width=\"1440\" height=\"900\" patternUnits=\"userSpaceOnUse\"><path d=\"".to_string();
    for _ in 0..40_000 {
        detail += &format!("M{} {}", r.below(1300), r.below(800));
        for _ in 0..8 {
            detail += &format!("l{} {}", r.below(41) as i64 - 20, r.below(41) as i64 - 20);
        }
    }
    detail += "\"/></pattern><rect width=\"1440\" height=\"900\" fill=\"url(#p)\"/>";
    for (name, body, h) in [("写真", photos, 7200), ("辺の多い図", detail, 900)] {
        let src = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"1440\" height=\"{h}\">{body}</svg>");
        let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
        let t = d.build(&crate::Resources::with_images(&Photo), &Never).unwrap();
        let e = t.estimate(&RenderOptions { scale: 2.0, ..RenderOptions::DEFAULT }, &Never);
        let e = e.unwrap_or_else(|e| panic!("{name}：{e:?}"));
        assert!(e.plan.work * 4 > RenderLimits::DEFAULT.plan_work, "{name}：小さすぎて試しにならない {}", e.plan.work);
    }
}
