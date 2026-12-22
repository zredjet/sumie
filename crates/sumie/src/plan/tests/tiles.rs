//! pattern のタイルを計画の段で描く手間：見積もり（[`Totals::tile_work`]）と、`render_tiles` の実際の払いを直に比べる（計画の
//! 全体で比べると、ほかの項の余裕に隠れる）。窓が格子の端をまたぐと中身を切れ端ごとに描き直す。

use super::*;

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

/// `src` のタイルを描く手間の（実際・見積もり）と、最後のタイルの窓がまたぐ軸（横・縦）。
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
    let wraps = tiles.first().map_or([false; 2], |t| [t.win[0] + t.win[1] > t.w, t.win[2] + t.win[3] > t.h]);
    (tb.work(), tot.tile_work + head, wraps)
}

/// タイルを描く手間は、どの中身・どの窓でも見積もりの内（S4 の 1 回目のレビューの重大：切れ端ごとに描き直す分を filter の中だけ
/// 数えていて、横にまたぐ窓の塗りで見積もりが通ったのに計画を断った）。
#[test]
fn drawing_tiles_fits_the_estimate() {
    let mut wrapped = [0u32; 2];
    let mut over = Vec::new();
    for (name, body, defs) in contents() {
        for (u, [x, y, w, h]) in USES {
            for scale in [1.0, 2.5] {
                let src = format!(
                    "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"200\" height=\"250\">{defs}<pattern id=\"p\" width=\"8\" height=\"40\" patternUnits=\"userSpaceOnUse\">{body}</pattern><rect x=\"{x}\" y=\"{y}\" width=\"{w}\" height=\"{h}\" fill=\"url(#p)\" transform=\"scale({scale})\"/></svg>"
                );
                let (got, est, wraps) = tile_cost(&src);
                for (n, w) in wrapped.iter_mut().zip(wraps) {
                    *n += u32::from(w);
                }
                if got > est {
                    over.push(format!("{name}・{u}・{scale} 倍：実際 {got} > 見積もり {est}"));
                }
            }
        }
    }
    assert!(over.is_empty(), "{} 件\n{}", over.len(), over.join("\n"));
    assert_eq!(wrapped, [150, 90], "窓が横・縦にまたぐ形の数");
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
