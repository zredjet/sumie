//! `probe --set m3` の試しの足し（単位 A の 2 回目のレビュー）：切り取りの反エイリアス・画像の縮小の段・pattern の格子・
//! clip の子の数・層の中のディザ・退化したグラデーション・marker の向き・display: contents の細部など。試しの SVG は
//! このリポジトリのために書いたもの。

use crate::probe::{GREEN, Probe};
use crate::probe_m3::{
    Filter, PixelFn, Px, Shot, Spread, Texels, conical, grad_model_dither, hex, png_data_url, round_pm, ss, stops,
};
use crate::probe_m3_cases::{on_red, shows_red, yes_no};

const BLUE: [u8; 3] = [0, 0, 255];

/// 中心 (cx, cy)・辺 `side`・回す角 `deg` の正方形の内か（画素の中心で切る候補と、面積の候補に使う）。
fn in_rot_square(x: f64, y: f64, (cx, cy): (f64, f64), side: f64, deg: f64) -> bool {
    let (s, c) = deg.to_radians().sin_cos();
    let (dx, dy) = (x - cx, y - cy);
    let (u, v) = (c * dx + s * dy, -s * dx + c * dy);
    u.abs() <= side / 2.0 && v.abs() <= side / 2.0
}

/// 軸に沿った矩形の内か。
fn in_rect(x: f64, y: f64, (x0, y0, w, h): (f64, f64, f64, f64)) -> bool {
    x >= x0 && x < x0 + w && y >= y0 && y < y0 + h
}

/// 色 `c` の領域を、画素の中心で切る候補（反エイリアスなし）。
fn center_cut(c: Px, inside: impl Fn(f64, f64) -> bool + Send + Sync + 'static) -> PixelFn {
    Box::new(
        move |x, y| {
            if inside(f64::from(x) + 0.5, f64::from(y) + 0.5) { round_pm(crate::probe_m3::pm(c)) } else { [0; 4] }
        },
    )
}

/// 色 `c` の領域を、面積で切る候補（反エイリアスあり）。
fn area_cut(c: Px, inside: impl Fn(f64, f64) -> bool + Send + Sync + 'static) -> PixelFn {
    ss(16, move |x, y| if inside(x, y) { c } else { crate::probe_m3::TRANSPARENT })
}

/// 切り取りの反エイリアスの試し（中身は切る領域を覆う単色。2 回目のレビュー：Chrome は marker の箱を画素の中心で切る）。
fn clip_shots() -> Vec<Shot> {
    let g = "切り取りの反エイリアス";
    let red = hex("#cc0000", 1.0);
    let sq = |x, y| in_rot_square(x, y, (50.3, 50.6), 20.0, 30.0);
    let r1 = (10.3, 10.6, 50.25, 40.5);
    let one_red = png_data_url(1, 1, &[[204, 0, 0, 255]]);
    vec![
        Shot::new(
            g,
            "clip-aa-marker",
            "marker の箱（20 × 20 を 30° 回し、中心 50.3,50.6）を中身が覆う：箱の縁を画素の中心で切るか、面積で切るか",
            100,
            100,
            "<marker id=\"m\" viewBox=\"0 0 10 10\" refX=\"5\" refY=\"5\" markerUnits=\"userSpaceOnUse\" markerWidth=\"20\" markerHeight=\"20\" orient=\"30\"><rect x=\"-5\" y=\"-5\" width=\"20\" height=\"20\" fill=\"#c00\"/></marker><path d=\"M10.3 50.6L50.3 50.6L90 50.6\" fill=\"none\" marker-mid=\"url(#m)\"/>",
        )
        .model("画素の中心で切る", center_cut(red, sq))
        .model("面積で切る", area_cut(red, sq)),
        Shot::new(
            g,
            "clip-aa-symbol",
            "use の symbol の表示の領域（x=10.3・y=10.6・50.25 × 40.5）を中身が覆う",
            100,
            100,
            "<symbol id=\"s\"><rect x=\"-50\" y=\"-50\" width=\"300\" height=\"300\" fill=\"#c00\"/></symbol><use href=\"#s\" x=\"10.3\" y=\"10.6\" width=\"50.25\" height=\"40.5\"/>",
        )
        .model("画素の中心で切る", center_cut(red, move |x, y| in_rect(x, y, r1)))
        .model("面積で切る", area_cut(red, move |x, y| in_rect(x, y, r1))),
        Shot::new(
            g,
            "clip-aa-image-slice",
            "image の preserveAspectRatio=slice の箱（同じ箱。1 × 1 の赤い画像）",
            100,
            100,
            &format!(
                "<image x=\"10.3\" y=\"10.6\" width=\"50.25\" height=\"40.5\" preserveAspectRatio=\"xMidYMid slice\" href=\"{one_red}\"/>"
            ),
        )
        .model("画素の中心で切る", center_cut(red, move |x, y| in_rect(x, y, r1)))
        .model("面積で切る", area_cut(red, move |x, y| in_rect(x, y, r1))),
        Shot::new(
            g,
            "clip-aa-mask-region",
            "mask の領域（userSpaceOnUse の同じ箱。中身は全面の白）",
            100,
            100,
            "<mask id=\"m\" maskUnits=\"userSpaceOnUse\" x=\"10.3\" y=\"10.6\" width=\"50.25\" height=\"40.5\"><rect width=\"100\" height=\"100\" fill=\"#fff\"/></mask><rect width=\"100\" height=\"100\" fill=\"#c00\" mask=\"url(#m)\"/>",
        )
        .model("画素の中心で切る", center_cut(red, move |x, y| in_rect(x, y, r1)))
        .model("面積で切る", area_cut(red, move |x, y| in_rect(x, y, r1))),
        Shot::new(
            g,
            "clip-aa-rotated-svg",
            "入れ子の svg を 30° 回した表示の領域（中心 50.3,50.6・20 × 20）",
            100,
            100,
            "<g transform=\"translate(50.3 50.6) rotate(30)\"><svg x=\"-10\" y=\"-10\" width=\"20\" height=\"20\"><rect x=\"-50\" y=\"-50\" width=\"200\" height=\"200\" fill=\"#c00\"/></svg></g>",
        )
        .model("画素の中心で切る", center_cut(red, sq))
        .model("面積で切る", area_cut(red, sq)),
    ]
}

/// 大きさ `w × h` の決まった模様（`alpha` なら α も変える）。
fn tex_n(w: u32, h: u32, alpha: bool) -> Vec<[u8; 4]> {
    (0..w * h)
        .map(|i| {
            let (x, y) = (i % w, i / w);
            let v = ((x * 37 + y * 91 + x * y * 7) % 256) as u8;
            let k = (((x / 4) + (y / 4)) % 2 * 255) as u8;
            let a = if alpha { ((x * 11 + y * 5) % 200 + 55) as u8 } else { 255 };
            [v, k, 255 - v, a]
        })
        .collect()
}

/// 元の模様（`sw × sh`）を `level` 段（2 × 2 の平均の切り捨て）縮めた格子から `w × h` に写す候補。
fn down_src(sw: u32, sh: u32, alpha: bool, w: u32, h: u32, level: u32, f: Filter) -> PixelFn {
    let mut t = Texels::from_straight(sw, sh, &tex_n(sw, sh, alpha));
    for _ in 0..level {
        t = t.half();
    }
    let (kx, ky) = (f64::from(t.w) / f64::from(w), f64::from(t.h) / f64::from(h));
    Box::new(move |x, y| round_pm(t.sample((f64::from(x) + 0.5) * kx, (f64::from(y) + 0.5) * ky, f, false)))
}

/// [`down_src`] と同じ段から、Skia の CPU 描画の固定小数の歩み（逆の倍率は f32 の 段の大きさ ÷ 描く大きさ、始めは 0）で
/// 写す候補（3 回目のレビュー）。
fn down_fixed(sw: u32, sh: u32, alpha: bool, w: u32, h: u32, level: u32) -> PixelFn {
    let mut t = Texels::from_straight(sw, sh, &tex_n(sw, sh, alpha));
    for _ in 0..level {
        t = t.half();
    }
    let inv = ((t.w as f32) / (w as f32), (t.h as f32) / (h as f32));
    Box::new(move |x, y| round_pm(t.sample_fixed(i64::from(x), i64::from(y), inv, 0)))
}

/// 画像の縮小の段の選び方の残り（2 回目のレビュー）。
fn image_shots() -> Vec<Shot> {
    let g = "画像（足し）";
    let mut v = Vec::new();
    for (name, what, sw, sh, w, h, alpha) in [
        (
            "img-down-xy2",
            "64 × 64 を 16 × 56 に（縮める比 0.25 と 0.875。相乗平均 0.47 なら段 1、大きい方なら段 0）",
            64u32,
            64u32,
            16u32,
            56u32,
            false,
        ),
        ("img-down-34", "64 × 64 を 34 × 34 に（元 ÷ 描く 1.88）", 64, 64, 34, 34, false),
        ("img-down-33", "64 × 64 を 33 × 33 に（元 ÷ 描く 1.94）", 64, 64, 33, 33, false),
        ("img-down-63", "63 × 63 を 16 × 16 に（奇数の辺の段）", 63, 63, 16, 16, false),
        ("img-down-100", "100 × 100 を 30 × 30 に（2 の冪でない大きさ）", 100, 100, 30, 30, false),
        ("img-down-alpha", "α のある 64 × 64 を 24 × 24 に", 64, 64, 24, 24, true),
    ] {
        let url = png_data_url(sw, sh, &tex_n(sw, sh, alpha));
        let body = format!("<image width=\"{w}\" height=\"{h}\" preserveAspectRatio=\"none\" href=\"{url}\"/>");
        v.push(
            Shot::new(g, name, what, w, h, &body)
                .model("段 0 から 1/16 の双線形", down_src(sw, sh, alpha, w, h, 0, Filter::Bilinear16))
                .model("段 1 から 1/16 の双線形", down_src(sw, sh, alpha, w, h, 1, Filter::Bilinear16))
                .model("段 2 から 1/16 の双線形", down_src(sw, sh, alpha, w, h, 2, Filter::Bilinear16))
                .model("段 0 から固定小数の歩み", down_fixed(sw, sh, alpha, w, h, 0))
                .model("段 1 から固定小数の歩み", down_fixed(sw, sh, alpha, w, h, 1)),
        );
    }
    let url64 = png_data_url(64, 64, &tex_n(64, 64, false));
    v.push(Shot::new(
        g,
        "img-down-rotate",
        "64 × 64 を 24 × 24 にして rotate(30)（回した縮小の段）",
        100,
        100,
        &format!(
            "<image x=\"38\" y=\"38\" width=\"24\" height=\"24\" preserveAspectRatio=\"none\" transform=\"rotate(30 50 50)\" href=\"{url64}\"/>"
        ),
    ));
    let url8 = png_data_url(8, 8, &tex_n(8, 8, false));
    v.push(
        Shot::new(
            g,
            "img-frac-pos",
            "8 × 8 を等倍で小数の位置（10.3, 10.6）に置く",
            30,
            30,
            &format!("<image x=\"10.3\" y=\"10.6\" width=\"8\" height=\"8\" href=\"{url8}\"/>"),
        )
        .model("1/16 の双線形（画像の外は透明・縁は切る）", {
            let t = Texels::from_straight(8, 8, &tex_n(8, 8, false));
            Box::new(move |x, y| {
                let (u, v) = (f64::from(x) + 0.5 - 10.3, f64::from(y) + 0.5 - 10.6);
                if !(0.0..8.0).contains(&u) || !(0.0..8.0).contains(&v) {
                    return [0; 4];
                }
                round_pm(t.sample(u, v, Filter::Bilinear16, false))
            })
        })
        .model("面積の被覆 × 端を延ばす 1/16 の双線形", {
            let t = Texels::from_straight(8, 8, &tex_n(8, 8, false));
            Box::new(move |x, y| {
                let (px, py) = (f64::from(x), f64::from(y));
                let ox = ((px + 1.0).min(18.3) - px.max(10.3)).max(0.0);
                let oy = ((py + 1.0).min(18.6) - py.max(10.6)).max(0.0);
                let cov = ox * oy;
                if cov <= 0.0 {
                    return [0; 4];
                }
                let s = t.sample(px + 0.5 - 10.3, py + 0.5 - 10.6, Filter::Bilinear16, false);
                round_pm([s[0] * cov, s[1] * cov, s[2] * cov, s[3] * cov])
            })
        }),
    );
    v
}

/// 軸に沿った矩形 `r` と画素の格子 (px, py)〜(px + 1, py + 1) を `k` 倍した所との重なりの割合（解析の面積）。
fn rect_cov(r: (f64, f64, f64, f64), (px, py): (f64, f64), k: (f64, f64)) -> f64 {
    let (x0, y0, x1, y1) = (px / k.0, py / k.1, (px + 1.0) / k.0, (py + 1.0) / k.1);
    let ox = (x1.min(r.0 + r.2) - x0.max(r.0)).max(0.0);
    let oy = (y1.min(r.1 + r.3) - y0.max(r.1)).max(0.0);
    ox * oy / ((x1 - x0) * (y1 - y0))
}

/// タイル（`tw × th`、中身は黒の矩形 `r`）を `nx × ny` の格子で描き（面積は解析）、線形の変形 `m` の逆で戻して双線形で写す候補。
fn rect_tile(r: (f64, f64, f64, f64), (tw, th): (f64, f64), (nx, ny): (u32, u32), m: [f64; 4]) -> PixelFn {
    let (kx, ky) = (f64::from(nx) / tw, f64::from(ny) / th);
    let mut px = Vec::with_capacity((nx * ny) as usize);
    for y in 0..ny {
        for x in 0..nx {
            let a = rect_cov(r, (f64::from(x), f64::from(y)), (kx, ky));
            let q = (a * 255.0).round();
            px.push([0.0, 0.0, 0.0, q / 255.0]);
        }
    }
    let tex = Texels { w: nx, h: ny, px };
    let det = m[0] * m[3] - m[1] * m[2];
    Box::new(move |x, y| {
        let (ux, uy) = (f64::from(x) + 0.5, f64::from(y) + 0.5);
        let qx = (m[3] * ux - m[2] * uy) / det;
        let qy = (-m[1] * ux + m[0] * uy) / det;
        round_pm(tex.sample(qx * kx, qy * ky, Filter::Bilinear, true))
    })
}

/// 理想（面積）：変形の逆で戻したタイルの矩形。
fn rect_ideal(r: (f64, f64, f64, f64), (tw, th): (f64, f64), m: [f64; 4]) -> PixelFn {
    let det = m[0] * m[3] - m[1] * m[2];
    ss(16, move |x, y| {
        let qx = (m[3] * x - m[2] * y) / det;
        let qy = (-m[1] * x + m[0] * y) / det;
        let (u, v) = (qx.rem_euclid(tw), qy.rem_euclid(th));
        if in_rect(u, v, r) { hex("#000000", 1.0) } else { crate::probe_m3::TRANSPARENT }
    })
}

/// pattern の格子の決まりの残り（中身は縁が小数の位置の矩形。2 回目のレビュー）。
fn pattern_shots() -> Vec<Shot> {
    let g = "pattern（足し）";
    let r = (0.55, 0.3, 2.1, 2.45);
    let tile = |pt: &str| {
        format!(
            "<pattern id=\"p\" patternUnits=\"userSpaceOnUse\" width=\"4\" height=\"4\" {pt}><rect x=\"0.55\" y=\"0.3\" width=\"2.1\" height=\"2.45\"/></pattern><rect width=\"128\" height=\"128\" fill=\"url(#p)\"/>"
        )
    };
    let tan30 = 30f64.to_radians().tan();
    let skew = [1.0, 0.0, tan30, 1.0];
    let sxy = [3.0, 0.0, 0.0, 1.5];
    let mut v = vec![
        Shot::new(g, "pat-skew-rect", "矩形のタイルを skewX(30)", 128, 128, &tile("patternTransform=\"skewX(30)\""))
            .model("理想（面積）", rect_ideal(r, (4.0, 4.0), skew))
            .model("格子 4 × 4", rect_tile(r, (4.0, 4.0), (4, 4), skew))
            .model("列の長さの格子 4 × 5", rect_tile(r, (4.0, 4.0), (4, 5), skew))
            .model("行の長さの格子 5 × 4", rect_tile(r, (4.0, 4.0), (5, 4), skew))
            .model("特異値の格子 6 × 4", rect_tile(r, (4.0, 4.0), (6, 4), skew))
            .model("特異値の格子 4 × 6", rect_tile(r, (4.0, 4.0), (4, 6), skew)),
        Shot::new(
            g,
            "pat-scale-xy-rect",
            "矩形のタイルを scale(3 1.5)",
            128,
            128,
            &tile("patternTransform=\"scale(3 1.5)\""),
        )
        .model("理想（面積）", rect_ideal(r, (4.0, 4.0), sxy))
        .model("軸ごとの格子 12 × 6", rect_tile(r, (4.0, 4.0), (12, 6), sxy))
        .model("大きい方の倍率の格子 12 × 12", rect_tile(r, (4.0, 4.0), (12, 12), sxy))
        .model("小さい方の倍率の格子 6 × 6", rect_tile(r, (4.0, 4.0), (6, 6), sxy)),
        Shot::new(
            g,
            "pat-down",
            "矩形のタイルを scale(0.3)（タイルが 1.2 画素）",
            128,
            128,
            &tile("patternTransform=\"scale(0.3)\""),
        )
        .model("理想（面積）", rect_ideal(r, (4.0, 4.0), [0.3, 0.0, 0.0, 0.3]))
        .model("切り上げた格子 2 × 2", rect_tile(r, (4.0, 4.0), (2, 2), [0.3, 0.0, 0.0, 0.3]))
        .model("ユーザー単位の格子 4 × 4", rect_tile(r, (4.0, 4.0), (4, 4), [0.3, 0.0, 0.0, 0.3])),
    ];
    // 描く座標系で 3000 画素のタイル（Skia・cc は大きなタイルを 2048 などに縮めて描くと見られる。Kura の巨大なタイルに関わる）
    let big = (0.0, 0.0, 3000.0, 3000.0);
    let rr = (10.3, 10.6, 30.25, 20.5);
    let wide = (10.3, 10.6, 30.25, 20.5);
    let wide_model = |kx: f64, ky: f64| -> PixelFn {
        Box::new(move |x, y| {
            let (u, v) = ((f64::from(x) + 0.5) * kx - 0.5, (f64::from(y) + 0.5) * ky - 0.5);
            let (x0, y0) = (u.floor(), v.floor());
            let (fx, fy) = (u - x0, v - y0);
            let mut a = 0.0;
            for (dx, dy, w) in [
                (0.0, 0.0, (1.0 - fx) * (1.0 - fy)),
                (1.0, 0.0, fx * (1.0 - fy)),
                (0.0, 1.0, (1.0 - fx) * fy),
                (1.0, 1.0, fx * fy),
            ] {
                let c = (rect_cov(wide, (x0 + dx, y0 + dy), (kx, ky)) * 255.0).round() / 255.0;
                a += c * w;
            }
            round_pm([0.0, 0.0, 0.0, a])
        })
    };
    v.push(
        Shot::new(
            g,
            "pat-huge-wide",
            "4000 × 1000 のタイル（面積は 2048² より小さい。辺の上限なら横だけ縮める）",
            100,
            100,
            "<pattern id=\"p\" patternUnits=\"userSpaceOnUse\" width=\"4000\" height=\"1000\"><rect x=\"10.3\" y=\"10.6\" width=\"30.25\" height=\"20.5\"/></pattern><rect width=\"100\" height=\"100\" fill=\"url(#p)\"/>",
        )
        .model("縮めない（面積の上限）", wide_model(1.0, 1.0))
        .model("横だけ 2048 に縮める（辺の上限）", wide_model(2048.0 / 4000.0, 1.0)),
    );
    v.push(
        Shot::new(
            g,
            "pat-huge",
            "3000 × 3000 のタイル（中に小数の位置の矩形 30.25 × 20.5）",
            100,
            100,
            "<pattern id=\"p\" patternUnits=\"userSpaceOnUse\" width=\"3000\" height=\"3000\"><rect x=\"10.3\" y=\"10.6\" width=\"30.25\" height=\"20.5\"/></pattern><rect width=\"100\" height=\"100\" fill=\"url(#p)\"/>",
        )
        .model("等倍の格子（理想）", ss(16, move |x, y| if in_rect(x, y, rr) { hex("#000000", 1.0) } else { crate::probe_m3::TRANSPARENT }))
        .model("2048 に縮めた格子を双線形で", {
            let k = 2048.0 / big.2;
            Box::new(move |x, y| {
                // 格子の画素の値は解析の面積で、写すのは双線形（必要な所だけ求める）
                let (u, v) = ((f64::from(x) + 0.5) * k - 0.5, (f64::from(y) + 0.5) * k - 0.5);
                let (x0, y0) = (u.floor(), v.floor());
                let (fx, fy) = (u - x0, v - y0);
                let mut a = 0.0;
                for (dx, dy, w) in [(0.0, 0.0, (1.0 - fx) * (1.0 - fy)), (1.0, 0.0, fx * (1.0 - fy)), (0.0, 1.0, (1.0 - fx) * fy), (1.0, 1.0, fx * fy)] {
                    let c = (rect_cov(rr, (x0 + dx, y0 + dy), (k, k)) * 255.0).round() / 255.0;
                    a += c * w;
                }
                round_pm([0.0, 0.0, 0.0, a])
            })
        }),
    );
    v
}

/// グラデーションの残り：放射のディザ・層の中・fill-opacity・linearRGB とディザ（2 回目のレビュー）。
fn grad_shots() -> Vec<Shot> {
    let g = "グラデーション（足し）";
    let rb = || stops(&[(0.0, hex("#ff0000", 1.0)), (1.0, hex("#0000ff", 1.0))]);
    let rb_xml = "<stop offset=\"0\" stop-color=\"#ff0000\"/><stop offset=\"1\" stop-color=\"#0000ff\"/>";
    let half = || stops(&[(0.0, hex("#ff0000", 0.5)), (1.0, hex("#0000ff", 0.5))]);
    let lin = |extra: &str, rect_attrs: &str| {
        format!(
            "<linearGradient id=\"g\" gradientUnits=\"userSpaceOnUse\" x1=\"0\" x2=\"256\">{rb_xml}</linearGradient>{extra}<rect width=\"256\" height=\"16\" fill=\"url(#g)\" {rect_attrs}/>"
        )
    };
    let lt = |x: f64, _y: f64| Some(x / 256.0);
    // 層の原点で位相がずれるか：中身を isolation: isolate の g に入れ、g の中で (3, 5) から描く
    let shifted: PixelFn = {
        let d = grad_model_dither(rb(), Spread::Pad, lt);
        Box::new(move |x, y| if (3..259).contains(&x) && (5..21).contains(&y) { d(x - 3, y - 5) } else { [0; 4] })
    };
    let canvas_pos: PixelFn = {
        let d = grad_model_dither(rb(), Spread::Pad, move |x, _| Some((x - 3.0) / 256.0));
        Box::new(move |x, y| if (3..259).contains(&x) && (5..21).contains(&y) { d(x, y) } else { [0; 4] })
    };
    vec![
        Shot::new(
            g,
            "grad-rad-dither",
            "radialGradient のディザ",
            100,
            100,
            &format!(
                "<radialGradient id=\"g\" gradientUnits=\"userSpaceOnUse\" cx=\"50\" cy=\"50\" r=\"40\">{rb_xml}</radialGradient><rect width=\"100\" height=\"100\" fill=\"url(#g)\"/>"
            ),
        )
        .model("2 つの円 ＋ 8 × 8 のディザ", grad_model_dither(rb(), Spread::Pad, |x, y| conical((x, y), (50.0, 50.0), 0.0, (50.0, 50.0), 40.0))),
        Shot::new(g, "grad-fill-opacity", "fill-opacity .5 のグラデーション（不透明度とディザの順）", 256, 16, &lin("", "fill-opacity=\".5\""))
            .model("α .5 の stop ＋ 8 × 8 のディザ", grad_model_dither(half(), Spread::Pad, lt))
            .model("α を先に 8 ビット（128）にし、色 × 128/255 にディザ", {
                let st = rb();
                Box::new(move |x, y| {
                    let t = (f64::from(x) + 0.5) / 256.0;
                    let c = crate::probe_m3::grad_color(&st, t, false);
                    let d = crate::probe_m3::dither(x, y);
                    let q = |v: f64| (v * 128.0 / 255.0 + d).round().clamp(0.0, 128.0) as u8;
                    [q(c[0]), q(c[1]), q(c[2]), 128]
                })
            }),
        Shot::new(
            g,
            "grad-layer-dither",
            "isolation: isolate の g の中で (3, 5) からの rect（ディザの位相が層の原点に依るか）",
            264,
            24,
            "<linearGradient id=\"g\" gradientUnits=\"userSpaceOnUse\" x1=\"3\" x2=\"259\"><stop offset=\"0\" stop-color=\"#ff0000\"/><stop offset=\"1\" stop-color=\"#0000ff\"/></linearGradient><g style=\"isolation:isolate\"><rect x=\"3\" y=\"5\" width=\"256\" height=\"16\" fill=\"url(#g)\"/></g>",
        )
        .model("ディザはキャンバスの位置で", canvas_pos)
        .model("ディザは中身の箱の左上からの位置で", shifted),
        Shot::new(
            g,
            "grad-layer-clip-dither",
            "clip-path（x=101..201）と isolation の g の中のグラデーション（層が小さくてもディザの位置が変わらないか）",
            264,
            24,
            "<linearGradient id=\"g\" gradientUnits=\"userSpaceOnUse\" x1=\"3\" x2=\"259\"><stop offset=\"0\" stop-color=\"#ff0000\"/><stop offset=\"1\" stop-color=\"#0000ff\"/></linearGradient><clipPath id=\"c\"><rect x=\"101\" y=\"0\" width=\"100\" height=\"24\"/></clipPath><g style=\"isolation:isolate\" clip-path=\"url(#c)\"><rect x=\"3\" y=\"5\" width=\"256\" height=\"16\" fill=\"url(#g)\"/></g>",
        )
        .model("ディザはキャンバスの位置で", {
            let d = grad_model_dither(rb(), Spread::Pad, move |x, _| Some((x - 3.0) / 256.0));
            Box::new(move |x, y| if (101..201).contains(&x) && (5..21).contains(&y) { d(x, y) } else { [0; 4] })
        })
        .model("ディザは切った層の左上（101, 5）からの位置で", {
            let d = grad_model_dither(rb(), Spread::Pad, move |x, _| Some((x + 98.0) / 256.0));
            Box::new(move |x, y| if (101..201).contains(&x) && (5..21).contains(&y) { d(x - 101, y - 5) } else { [0; 4] })
        }),
    ]
}

/// 閉じた部分パスが 2 つの形と、z のあとに続く形の marker の基準の絵（2 回目のレビュー）。
fn marker_shots() -> Vec<Shot> {
    let g = "marker（足し）";
    let arrow = "<marker id=\"m\" viewBox=\"0 0 10 10\" refX=\"5\" refY=\"5\" markerWidth=\"6\" markerHeight=\"6\" orient=\"auto\"><path d=\"M0 0L10 5L0 10z\" fill=\"#c00\"/></marker>";
    let line = "fill=\"none\" stroke=\"#000\" stroke-width=\"2\" marker-start=\"url(#m)\" marker-mid=\"url(#m)\" marker-end=\"url(#m)\"";
    let stroke = "fill=\"none\" stroke=\"#000\" stroke-width=\"2\"";
    let arrow_at = |x: f64, y: f64, deg: f64| {
        format!(
            "<path d=\"M0 0L10 5L0 10z\" fill=\"#c00\" transform=\"translate({x} {y}) rotate({deg}) scale(1.2) translate(-5 -5)\"/>"
        )
    };
    let ang = |dx: f64, dy: f64| dy.atan2(dx).to_degrees();
    let bis = |a: f64, b: f64| {
        let b = if (b - a).abs() > 180.0 { if b < a { b + 360.0 } else { b - 360.0 } } else { b };
        (a + b) / 2.0
    };
    // 2 つの閉じた三角：頂点 (20,y0)(80,y0)(50,y0+35)
    let (f, s2, cl) = (ang(60.0, 0.0), ang(-30.0, 35.0), ang(-30.0, -35.0));
    let mut two = format!("<path d=\"M20 10L80 10L50 45zM20 55L80 55L50 90z\" {stroke}/>");
    for y0 in [10.0, 55.0] {
        two += &arrow_at(20.0, y0, bis(cl, f));
        two += &arrow_at(80.0, y0, bis(f, s2));
        two += &arrow_at(50.0, y0 + 35.0, bis(s2, cl));
        two += &arrow_at(20.0, y0, bis(cl, f));
    }
    let mut v = vec![
        Shot::new(
            g,
            "marker-closed-two-ref",
            "閉じた部分パスが 2 つ（頭・閉じる頂点・次の部分パスの頭をみな二等分に向けた基準の絵）",
            100,
            100,
            &format!("{arrow}<path d=\"M20 10L80 10L50 45zM20 55L80 55L50 90z\" {line}/>"),
        )
        .reference(&two),
    ];
    // z のあとに続く区間：(20,20) の頭と閉じる頂点は二等分。続く部分パスの頭（暗黙の頭）の向きを 3 通りと、暗黙の頭に描かない
    // 形（5 個）の基準の絵で。中身を fill-opacity .5 にした版は、重なりの数が濃さに出る（3 回目のレビュー：Chrome は暗黙の頭に
    // 描かないと見られる）
    let (f, s2, cl) = (ang(60.0, 0.0), ang(-30.0, 60.0), ang(-30.0, -60.0));
    let out = ang(70.0, 70.0);
    let arrow_op = |x: f64, y: f64, deg: f64, half: bool| {
        let op = if half { " fill-opacity=\".5\"" } else { "" };
        format!(
            "<path d=\"M0 0L10 5L0 10z\" fill=\"#c00\"{op} transform=\"translate({x} {y}) rotate({deg}) scale(1.2) translate(-5 -5)\"/>"
        )
    };
    for (name, what, v4, half) in [
        ("marker-after-z-out", "z のあと：暗黙の頭は出る向き（45°。6 個）", Some(out), false),
        ("marker-after-z-bis", "z のあと：暗黙の頭は閉じる区間と出る向きの二等分（6 個）", Some(bis(cl, out)), false),
        ("marker-after-z-closed", "z のあと：暗黙の頭も閉じた部分パスの二等分（6 個）", Some(bis(cl, f)), false),
        ("marker-after-z-five", "z のあと：暗黙の頭には描かない（5 個）", None, false),
        ("marker-after-z-five-half", "中身を fill-opacity .5 にした形：暗黙の頭に描かない 5 個の基準", None, true),
        (
            "marker-after-z-six-half",
            "中身を fill-opacity .5 にした形：暗黙の頭も二等分の 6 個の基準",
            Some(bis(cl, f)),
            true,
        ),
    ] {
        let mut body = format!(
            "<path d=\"M20 20L80 20L50 80zL90 90\" {stroke}/>{}{}{}{}",
            arrow_op(20.0, 20.0, bis(cl, f), half),
            arrow_op(80.0, 20.0, bis(f, s2), half),
            arrow_op(50.0, 80.0, bis(s2, cl), half),
            arrow_op(20.0, 20.0, bis(cl, f), half)
        );
        if let Some(a) = v4 {
            body += &arrow_op(20.0, 20.0, a, half);
        }
        body += &arrow_op(90.0, 90.0, out, half);
        let marker =
            if half { arrow.replace("fill=\"#c00\"", "fill=\"#c00\" fill-opacity=\".5\"") } else { arrow.to_string() };
        v.push(
            Shot::new(g, name, what, 100, 100, &format!("{marker}<path d=\"M20 20L80 20L50 80zL90 90\" {line}/>"))
                .reference(&body),
        );
    }
    v
}

/// opacity の畳み込みと box-shadow の試しの直し（2 回目のレビュー）。
fn misc_shots() -> Vec<Shot> {
    vec![
        Shot::new(
            "不透明度と混ぜ方（足し）",
            "opacity-group-single",
            "g の opacity .5 と子の円 1 つ（fill-opacity .5 で描いた絵と比べる。縁で層と畳み込みが分かれるか）",
            100,
            100,
            "<g opacity=\".5\"><circle cx=\"50.3\" cy=\"49.7\" r=\"37.3\" fill=\"#00ff00\"/></g>",
        )
        .reference("<circle cx=\"50.3\" cy=\"49.7\" r=\"37.3\" fill=\"#00ff00\" fill-opacity=\".5\"/>"),
        Shot::new(
            "CSS（足し）",
            "box-shadow-visible",
            "根の box-shadow: inset 0 0 10px #000（中身は真ん中の 60 × 60。Chrome の絵）",
            100,
            100,
            "<style>svg{box-shadow:inset 0 0 10px #000}</style><rect x=\"20\" y=\"20\" width=\"60\" height=\"60\" fill=\"#0a0\"/>",
        ),
    ]
}

pub(crate) fn shots() -> Vec<Shot> {
    let mut v = clip_shots();
    v.extend(image_shots());
    v.extend(pattern_shots());
    v.extend(grad_shots());
    v.extend(marker_shots());
    v.extend(misc_shots());
    v
}

pub(crate) fn points() -> Vec<Probe> {
    let gr = "グラデーション（足し）";
    let cl = "clip（足し）";
    let cs = "CSS（足し）";
    let is = "隔てた群（足し）";
    let seam = |extra: usize, child: &str| {
        format!(
            "<clipPath id=\"c\"><rect width=\"50.5\" height=\"100\"/>{child}{}</clipPath><rect width=\"100\" height=\"100\" fill=\"green\" clip-path=\"url(#c)\"/>",
            (0..extra)
                .map(|i| format!("<rect x=\"{}\" y=\"200\" width=\"1\" height=\"1\"/>", i * 2))
                .collect::<String>()
        )
    };
    let right = "<rect x=\"50.5\" width=\"49.5\" height=\"100\"/>";
    // 継ぎ目の列 50 が緑（α 255）なら 1 つの形に合わせている。重ねると α 191 ほどで、赤の地と混ざる
    let seam_probe = |name: &'static str, what: &'static str, body: String| {
        let mut p = on_red(cl, name, what, &body, (50, 50));
        p.no = [96, 96, 0];
        p
    };
    let mut v = vec![
        seam_probe("clip-seam-42", "継ぎ目の 2 つの rect ＋ 外の 40（子 42）：1 つの形に合わせるか", seam(40, right)),
        seam_probe("clip-seam-43", "継ぎ目の 2 つの rect ＋ 外の 41（子 43）", seam(41, right)),
        seam_probe(
            "clip-seam-clipchild",
            "継ぎ目の右の rect に clip-path（全面）を持たせる（子 2）",
            format!(
                "<clipPath id=\"d\"><rect width=\"100\" height=\"100\"/></clipPath>{}",
                seam(0, "<rect x=\"50.5\" width=\"49.5\" height=\"100\" clip-path=\"url(#d)\"/>")
            ),
        ),
        seam_probe(
            "clip-seam-use",
            "継ぎ目の右を use にする（子 2）",
            format!(
                "<defs><rect id=\"rr\" x=\"50.5\" width=\"49.5\" height=\"100\"/></defs>{}",
                seam(0, "<use href=\"#rr\"/>")
            ),
        ),
        on_red(
            gr,
            "grad-degenerate-lin",
            "x1 = x2・y1 = y2 の linearGradient は最後の stop の色（緑）",
            "<linearGradient id=\"g\" x1=\".5\" x2=\".5\"><stop offset=\"0\" stop-color=\"blue\"/><stop offset=\"1\" stop-color=\"green\"/></linearGradient><rect width=\"100\" height=\"100\" fill=\"url(#g)\"/>",
            (50, 50),
        ),
        on_red(
            gr,
            "grad-degenerate-rad",
            "r = 0 の radialGradient は最後の stop の色（緑）",
            "<radialGradient id=\"g\" r=\"0\"><stop offset=\"0\" stop-color=\"blue\"/><stop offset=\"1\" stop-color=\"green\"/></radialGradient><rect width=\"100\" height=\"100\" fill=\"url(#g)\"/>",
            (50, 50),
        ),
        yes_no(
            on_red(
                gr,
                "grad-degenerate-fr",
                "同じ中心で fr = r の radialGradient（緑なら最後の stop、青なら最初の stop）",
                "<radialGradient id=\"g\" r=\".4\" fr=\".4\"><stop offset=\"0\" stop-color=\"blue\"/><stop offset=\"1\" stop-color=\"green\"/></radialGradient><rect width=\"100\" height=\"100\" fill=\"url(#g)\"/>",
                (50, 50),
            ),
            GREEN,
            BLUE,
        ),
        on_red(
            cs,
            "display-contents-g-transform",
            "display: contents の g の transform は効かない（子は元の位置の 0..50）",
            "<g transform=\"translate(50 0)\" style=\"display:contents\"><rect width=\"50\" height=\"100\" fill=\"green\"/></g>",
            (25, 50),
        ),
        on_red(
            cs,
            "display-contents-g-opacity",
            "display: contents の g の opacity 0 は効かない（子は描く）",
            "<g opacity=\"0\" style=\"display:contents\"><rect width=\"100\" height=\"100\" fill=\"green\"/></g>",
            (50, 50),
        ),
        on_red(
            cs,
            "display-contents-use-x",
            "display: contents の use の x=50 は効かない（中身は 0..50）",
            "<defs><rect id=\"r\" width=\"50\" height=\"100\" fill=\"green\"/></defs><use href=\"#r\" x=\"50\" style=\"display:contents\"/>",
            (25, 50),
        ),
        shows_red(
            cs,
            "display-contents-svg-viewbox",
            "display: contents の入れ子の svg の viewBox（0 0 50 50 で 2 倍）は効かない（中身は 50 × 50 のまま）",
            "<svg width=\"100\" height=\"100\" viewBox=\"0 0 50 50\" style=\"display:contents\"><rect width=\"50\" height=\"50\" fill=\"green\"/></svg>",
            (75, 75),
        ),
        on_red(
            cs,
            "display-contents-svg-clip",
            "display: contents の入れ子の svg（幅 50）の切り取りは効かない（幅 100 の中身が出る）",
            "<svg width=\"50\" height=\"100\" style=\"display:contents\"><rect width=\"100\" height=\"100\" fill=\"green\"/></svg>",
            (75, 50),
        ),
        on_red(
            cs,
            "transform-box-border",
            "transform-box: border-box（stroke-box と同じ。原点は線の箱の左上）",
            "<rect x=\"30\" y=\"40\" width=\"40\" height=\"20\" fill=\"green\" stroke=\"green\" stroke-width=\"20\" style=\"transform-box:border-box;transform-origin:0 0;transform:rotate(90deg)\"/>",
            (10, 70),
        ),
        on_red(
            cs,
            "rect-inline-size-and-width",
            "rect に width=30 と inline-size: 100px（論理の大きさが勝つ）",
            "<rect width=\"30\" height=\"100\" fill=\"green\" style=\"inline-size:100px\"/>",
            (90, 50),
        ),
    ];
    // 隔てた群の残り：CSS の transform と 3 次元の変形
    let iso = |name: &'static str, what: &'static str, style: &str| {
        yes_no(
            on_red(
                is,
                name,
                what,
                &format!(
                    "<g style=\"{style}\"><rect width=\"100\" height=\"100\" fill=\"#00ff00\" style=\"mix-blend-mode:multiply\"/></g>"
                ),
                (50, 50),
            ),
            [0, 255, 0],
            [0, 0, 0],
        )
    };
    v.push(iso("iso-css-transform", "CSS の transform: translate(0px) の g", "transform:translate(0px)"));
    v.push(iso("iso-3d-transform", "3 次元の transform: translateZ(0) の g", "transform:translateZ(0)"));
    // 3 回目のレビューの足し
    let extra = |extra_children: usize, hidden: &str| {
        format!(
            "<clipPath id=\"c\"><rect width=\"50.5\" height=\"100\"/><rect x=\"50.5\" width=\"49.5\" height=\"100\"/>{hidden}{}</clipPath><rect width=\"100\" height=\"100\" fill=\"green\" clip-path=\"url(#c)\"/>",
            (0..extra_children)
                .map(|i| format!("<rect x=\"{}\" y=\"200\" width=\"1\" height=\"1\"/>", i * 2))
                .collect::<String>()
        )
    };
    let mut p = on_red(
        cl,
        "clip-seam-43-hidden",
        "子 43 のうち 1 つが display: none（数えなければ 42 で 1 つの形に合わせる）",
        &extra(40, "<rect x=\"300\" y=\"300\" width=\"1\" height=\"1\" style=\"display:none\"/>"),
        (50, 50),
    );
    p.no = [96, 96, 0];
    v.push(p);
    v.extend([
        shows_red(
            cs,
            "transform-box-border-b",
            "transform-box: border-box の原点が線の箱なら (30,60) は塗らず、図形の箱なら塗る",
            "<rect x=\"30\" y=\"40\" width=\"40\" height=\"20\" fill=\"green\" stroke=\"green\" stroke-width=\"20\" style=\"transform-box:border-box;transform-origin:0 0;transform:rotate(90deg)\"/>",
            (30, 60),
        ),
        shows_red(
            cs,
            "rect-inline-size-then-width",
            "style に inline-size: 100px のあとに width: 30px（あとの宣言が勝てば幅 30）",
            "<rect height=\"100\" fill=\"green\" style=\"inline-size:100px;width:30px\"/>",
            (90, 50),
        ),
        on_red(
            cs,
            "rect-width-then-inline-size",
            "style に width: 30px のあとに inline-size: 100px（あとの宣言が勝てば幅 100）",
            "<rect height=\"100\" fill=\"green\" style=\"width:30px;inline-size:100px\"/>",
            (90, 50),
        ),
        on_red(
            cs,
            "display-contents-inherit",
            "display: contents の g の fill は子に受け継ぐ",
            "<g fill=\"green\" style=\"display:contents\"><rect width=\"100\" height=\"100\"/></g>",
            (50, 50),
        ),
        on_red(
            gr,
            "grad-degenerate-lin-repeat",
            "x1 = x2 の linearGradient の repeat（最後の stop の緑か、平均の色か）",
            "<linearGradient id=\"g\" x1=\".5\" x2=\".5\" spreadMethod=\"repeat\"><stop offset=\"0\" stop-color=\"blue\"/><stop offset=\"1\" stop-color=\"green\"/></linearGradient><rect width=\"100\" height=\"100\" fill=\"url(#g)\"/>",
            (50, 50),
        ),
        on_red(
            gr,
            "grad-degenerate-lin-reflect",
            "x1 = x2 の linearGradient の reflect",
            "<linearGradient id=\"g\" x1=\".5\" x2=\".5\" spreadMethod=\"reflect\"><stop offset=\"0\" stop-color=\"blue\"/><stop offset=\"1\" stop-color=\"green\"/></linearGradient><rect width=\"100\" height=\"100\" fill=\"url(#g)\"/>",
            (50, 50),
        ),
        on_red(
            gr,
            "grad-degenerate-rad-repeat",
            "r = 0 の radialGradient の repeat",
            "<radialGradient id=\"g\" r=\"0\" spreadMethod=\"repeat\"><stop offset=\"0\" stop-color=\"blue\"/><stop offset=\"1\" stop-color=\"green\"/></radialGradient><rect width=\"100\" height=\"100\" fill=\"url(#g)\"/>",
            (50, 50),
        ),
        on_red(
            gr,
            "grad-degenerate-fr-out",
            "同じ中心で fr = r の円の外（角の (5,5)。緑なら最後の stop）",
            "<radialGradient id=\"g\" r=\".4\" fr=\".4\"><stop offset=\"0\" stop-color=\"blue\"/><stop offset=\"1\" stop-color=\"green\"/></radialGradient><rect width=\"100\" height=\"100\" fill=\"url(#g)\"/>",
            (5, 5),
        ),
    ]);
    v
}
