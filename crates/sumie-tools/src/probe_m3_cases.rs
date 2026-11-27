//! `probe --set m3` の試しの中身（[`crate::probe_m3`]）。ADR-113 (9) の「単位 A の照らしを見せてから決めるもの」を
//! 群ごとに並べる。試しの SVG はこのリポジトリのために書いたもの。

use crate::probe::{GREEN, Probe, RED, svg};
use crate::probe_m3::{
    Filter, PixelFn, Px, Shot, Spread, TRANSPARENT, Texels, conical, grad_model, hairline, hex, png_data_url, round_pm,
    ss, stops,
};

const BLACK: [u8; 3] = [0, 0, 0];
const LIME: [u8; 3] = [0, 255, 0];

fn red_px() -> Px {
    hex("#ff0000", 1.0)
}
fn blue_px() -> Px {
    hex("#0000ff", 1.0)
}

/// 横に x1..x2 の linearGradient の t。
fn lin_t(x1: f64, x2: f64) -> impl Fn(f64, f64) -> Option<f64> + Send + Sync + 'static {
    move |x, _| Some((x - x1) / (x2 - x1))
}

fn grad_shots() -> Vec<Shot> {
    let g = "グラデーション";
    let rb = || stops(&[(0.0, red_px()), (1.0, blue_px())]);
    let lin = |stops_xml: &str, extra: &str, w: u32| {
        format!(
            "<linearGradient id=\"g\" gradientUnits=\"userSpaceOnUse\" x1=\"0\" y1=\"0\" x2=\"{w}\" y2=\"0\" {extra}>{stops_xml}</linearGradient><rect width=\"{w}\" height=\"8\" fill=\"url(#g)\"/>"
        )
    };
    let rb_xml = "<stop offset=\"0\" stop-color=\"#ff0000\"/><stop offset=\"1\" stop-color=\"#0000ff\"/>";
    let mut v = vec![
        Shot::new(g, "grad-lin-opaque", "不透明な 2 色（赤 → 青）の補間と丸め・ディザ", 256, 8, &lin(rb_xml, "", 256))
            .model("四捨五入", grad_model(rb(), Spread::Pad, false, None, false, lin_t(0.0, 256.0)))
            .model("切り捨て", grad_model(rb(), Spread::Pad, false, None, true, lin_t(0.0, 256.0)))
            .model("256 段の表", grad_model(rb(), Spread::Pad, false, Some(256.0), false, lin_t(0.0, 256.0)))
            .rows()
            .sample("左端", 0, 4)
            .sample("1/4", 64, 4)
            .sample("真ん中", 128, 4)
            .sample("右端", 255, 4),
    ];
    let ra_xml =
        "<stop offset=\"0\" stop-color=\"#ff0000\"/><stop offset=\"1\" stop-color=\"#0000ff\" stop-opacity=\"0\"/>";
    let ra = || stops(&[(0.0, red_px()), (1.0, hex("#0000ff", 0.0))]);
    v.push(
        Shot::new(
            g,
            "grad-lin-alpha",
            "不透明な赤 → 透明な青（補間を乗算済みでするか）",
            256,
            8,
            &lin(ra_xml, "", 256),
        )
        .model("乗算しない色で補間", grad_model(ra(), Spread::Pad, false, None, false, lin_t(0.0, 256.0)))
        .model("乗算済みで補間", grad_model(ra(), Spread::Pad, true, None, false, lin_t(0.0, 256.0)))
        .rows()
        .sample("1/4", 64, 4)
        .sample("真ん中", 128, 4)
        .sample("3/4", 192, 4),
    );
    let sm_xml = "<stop offset=\"0\" stop-color=\"#ff0000\" stop-opacity=\".8\"/><stop offset=\"1\" stop-color=\"#00ff00\" stop-opacity=\".2\"/>";
    let sm = || stops(&[(0.0, hex("#ff0000", 0.8)), (1.0, hex("#00ff00", 0.2))]);
    v.push(
        Shot::new(g, "grad-lin-semi", "半透明どうし（赤 .8 → 緑 .2）", 256, 8, &lin(sm_xml, "", 256))
            .model("乗算しない色で補間", grad_model(sm(), Spread::Pad, false, None, false, lin_t(0.0, 256.0)))
            .model("乗算済みで補間", grad_model(sm(), Spread::Pad, true, None, false, lin_t(0.0, 256.0)))
            .rows()
            .sample("真ん中", 128, 4),
    );
    let dk_xml = "<stop offset=\"0\" stop-color=\"#000000\"/><stop offset=\"1\" stop-color=\"#202020\"/>";
    let dk = || stops(&[(0.0, hex("#000000", 1.0)), (1.0, hex("#202020", 1.0))]);
    v.push(
        Shot::new(
            g,
            "grad-dither",
            "ゆるい暗い傾き（黒 → #202020 を 512 画素。ディザがあれば行で揺れる）",
            512,
            8,
            &lin(dk_xml, "", 512),
        )
        .model("四捨五入", grad_model(dk(), Spread::Pad, false, None, false, lin_t(0.0, 512.0)))
        .rows(),
    );
    let hard_xml = "<stop offset=\"0\" stop-color=\"#ff0000\"/><stop offset=\".5\" stop-color=\"#ff0000\"/><stop offset=\".5\" stop-color=\"#0000ff\"/><stop offset=\".3\" stop-color=\"#00ff00\"/><stop offset=\"1\" stop-color=\"#ffff00\"/>";
    let hard = || {
        stops(&[
            (0.0, red_px()),
            (0.5, red_px()),
            (0.5, blue_px()),
            (0.3, hex("#00ff00", 1.0)),
            (1.0, hex("#ffff00", 1.0)),
        ])
    };
    v.push(
        Shot::new(
            g,
            "grad-hard",
            "同じ offset の stop（境）と、前より小さい offset（.3 は .5 に）",
            256,
            8,
            &lin(hard_xml, "", 256),
        )
        .model("SVG の決まり", grad_model(hard(), Spread::Pad, false, None, false, lin_t(0.0, 256.0)))
        .rows()
        .sample("境の左", 127, 4)
        .sample("境の右", 128, 4),
    );
    for (name, what, sp, word) in [
        ("grad-pad", "spreadMethod=pad（64〜128 の外は端の色）", Spread::Pad, "pad"),
        ("grad-reflect", "spreadMethod=reflect", Spread::Reflect, "reflect"),
        ("grad-repeat", "spreadMethod=repeat", Spread::Repeat, "repeat"),
    ] {
        let body = format!(
            "<linearGradient id=\"g\" gradientUnits=\"userSpaceOnUse\" x1=\"64\" y1=\"0\" x2=\"128\" y2=\"0\" spreadMethod=\"{word}\">{rb_xml}</linearGradient><rect width=\"256\" height=\"8\" fill=\"url(#g)\"/>"
        );
        v.push(
            Shot::new(g, name, what, 256, 8, &body)
                .model("式", grad_model(rb(), sp, false, None, false, lin_t(64.0, 128.0)))
                .rows(),
        );
    }
    let rad = |attrs: &str, spread_word: &str| {
        format!(
            "<radialGradient id=\"g\" gradientUnits=\"userSpaceOnUse\" {attrs} spreadMethod=\"{spread_word}\">{rb_xml}</radialGradient><rect width=\"100\" height=\"100\" fill=\"url(#g)\"/>"
        )
    };
    let radial = |f: (f64, f64), fr: f64, c: (f64, f64), r: f64, sp: Spread| -> PixelFn {
        grad_model(rb(), sp, false, None, false, move |x, y| conical((x, y), f, fr, c, r))
    };
    v.push(
        Shot::new(
            g,
            "grad-rad-basic",
            "radialGradient（中心 50,50・半径 40）",
            100,
            100,
            &rad("cx=\"50\" cy=\"50\" r=\"40\"", "pad"),
        )
        .model("式", radial((50.0, 50.0), 0.0, (50.0, 50.0), 40.0, Spread::Pad)),
    );
    v.push(
        Shot::new(
            g,
            "grad-rad-focal-in",
            "焦点が円の中（fx=30）",
            100,
            100,
            &rad("cx=\"50\" cy=\"50\" r=\"40\" fx=\"30\" fy=\"50\"", "pad"),
        )
        .model("2 つの円", radial((30.0, 50.0), 0.0, (50.0, 50.0), 40.0, Spread::Pad)),
    );
    v.push(
        Shot::new(
            g,
            "grad-rad-focal-out",
            "焦点が円の外（fx=95。中心から 45 > 半径 40）",
            100,
            100,
            &rad("cx=\"50\" cy=\"50\" r=\"40\" fx=\"95\" fy=\"50\"", "pad"),
        )
        .model("SVG 2 の円錐（外は透明）", radial((95.0, 50.0), 0.0, (50.0, 50.0), 40.0, Spread::Pad))
        .model("焦点を円の縁に寄せる（SVG 1.1）", radial((90.0, 50.0), 0.0, (50.0, 50.0), 40.0, Spread::Pad))
        .model("焦点を縁の 0.99 に寄せる", radial((89.6, 50.0), 0.0, (50.0, 50.0), 40.0, Spread::Pad))
        .sample("右の外", 98, 50)
        .sample("上の外", 50, 5),
    );
    v.push(
        Shot::new(
            g,
            "grad-rad-fr",
            "fr=10（焦点の円の半径）",
            100,
            100,
            &rad("cx=\"50\" cy=\"50\" r=\"40\" fr=\"10\"", "pad"),
        )
        .model("2 つの円", radial((50.0, 50.0), 10.0, (50.0, 50.0), 40.0, Spread::Pad))
        .model("fr を読まない", radial((50.0, 50.0), 0.0, (50.0, 50.0), 40.0, Spread::Pad)),
    );
    v.push(
        Shot::new(
            g,
            "grad-rad-fr-big",
            "fr=50 が r=40 より大きい",
            100,
            100,
            &rad("cx=\"50\" cy=\"50\" r=\"40\" fr=\"50\"", "pad"),
        )
        .model("2 つの円", radial((50.0, 50.0), 50.0, (50.0, 50.0), 40.0, Spread::Pad))
        .model("fr を読まない", radial((50.0, 50.0), 0.0, (50.0, 50.0), 40.0, Spread::Pad)),
    );
    v.push(
        Shot::new(
            g,
            "grad-rad-focal-fr",
            "焦点が中にあり fr=5（fx=30）",
            100,
            100,
            &rad("cx=\"50\" cy=\"50\" r=\"40\" fx=\"30\" fy=\"50\" fr=\"5\"", "pad"),
        )
        .model("2 つの円", radial((30.0, 50.0), 5.0, (50.0, 50.0), 40.0, Spread::Pad)),
    );
    v.push(
        Shot::new(
            g,
            "grad-rad-reflect",
            "radialGradient の reflect（半径 20）",
            100,
            100,
            &rad("cx=\"50\" cy=\"50\" r=\"20\"", "reflect"),
        )
        .model("式", radial((50.0, 50.0), 0.0, (50.0, 50.0), 20.0, Spread::Reflect)),
    );
    v.push(
        Shot::new(
            g,
            "grad-obb-ellipse",
            "objectBoundingBox の radialGradient（200 × 50 の rect で楕円になる）",
            200,
            50,
            &format!(
                "<radialGradient id=\"g\">{rb_xml}</radialGradient><rect width=\"200\" height=\"50\" fill=\"url(#g)\"/>"
            ),
        )
        .model(
            "式",
            grad_model(rb(), Spread::Pad, false, None, false, |x, y| {
                let (u, v) = (x / 200.0 - 0.5, y / 50.0 - 0.5);
                Some((u * u + v * v).sqrt() / 0.5)
            }),
        ),
    );
    let tan30 = (30f64).to_radians().tan();
    v.push(
        Shot::new(
            g,
            "grad-skew",
            "gradientTransform=skewX(30) の linearGradient",
            100,
            100,
            &format!(
                "<linearGradient id=\"g\" gradientUnits=\"userSpaceOnUse\" x1=\"0\" x2=\"100\" gradientTransform=\"skewX(30)\">{rb_xml}</linearGradient><rect width=\"100\" height=\"100\" fill=\"url(#g)\"/>"
            ),
        )
        .model("式", grad_model(rb(), Spread::Pad, false, None, false, move |x, y| Some((x - tan30 * y) / 100.0))),
    );
    v
}

/// 8 × 8 の格子（4 × 4 の黒が 2 つ、ほかは白）のタイルの色。
fn checker(qx: f64, qy: f64, cell: f64) -> Px {
    let i = (qx / cell).floor() as i64 + (qy / cell).floor() as i64;
    if i.rem_euclid(2) == 0 { hex("#000000", 1.0) } else { hex("#ffffff", 1.0) }
}

/// タイルの中の円（中心 2,2・半径 1.5 の黒。白の地）。タイルは 4 × 4。
fn dot(qx: f64, qy: f64) -> Px {
    let (u, v) = (qx.rem_euclid(4.0) - 2.0, qy.rem_euclid(4.0) - 2.0);
    if u * u + v * v <= 2.25 { hex("#000000", 1.0) } else { hex("#ffffff", 1.0) }
}

/// 描く座標の点を、回す角 `deg`・倍率 `k` の逆でタイルの座標に戻す。
fn inv(x: f64, y: f64, deg: f64, k: f64) -> (f64, f64) {
    let (s, c) = deg.to_radians().sin_cos();
    ((c * x + s * y) / k, (-s * x + c * y) / k)
}

/// タイルを描く座標系の格子で描いて（`tex_scale` 画素が 1 単位）写す候補。
fn tile_model(tex: Texels, tex_scale: f64, deg: f64, k: f64, f: Filter) -> PixelFn {
    Box::new(move |x, y| {
        let (qx, qy) = inv(f64::from(x) + 0.5, f64::from(y) + 0.5, deg, k);
        round_pm(tex.sample(qx * tex_scale, qy * tex_scale, f, true))
    })
}

fn pattern_shots() -> Vec<Shot> {
    let g = "pattern";
    let checker_tile = "<pattern id=\"p\" patternUnits=\"userSpaceOnUse\" width=\"8\" height=\"8\" PT><rect width=\"8\" height=\"8\" fill=\"#fff\"/><rect width=\"4\" height=\"4\"/><rect x=\"4\" y=\"4\" width=\"4\" height=\"4\"/></pattern>";
    let dot_tile = "<pattern id=\"p\" patternUnits=\"userSpaceOnUse\" width=\"4\" height=\"4\" PT><rect width=\"4\" height=\"4\" fill=\"#fff\"/><circle cx=\"2\" cy=\"2\" r=\"1.5\"/></pattern>";
    let fill = |tile: &str, pt: &str, w: u32| {
        format!("{}<rect width=\"{w}\" height=\"{w}\" fill=\"url(#p)\"/>", tile.replace("PT", pt))
    };
    let chk = || Texels::raster(8, 8, 1.0, 1, |x, y| checker(x, y, 4.0));
    let mut v = Vec::new();
    v.push(
        Shot::new(
            g,
            "pat-rotate",
            "4 × 4 の格子のタイルを rotate(30)（S5 の形）",
            128,
            128,
            &fill(checker_tile, "patternTransform=\"rotate(30)\"", 128),
        )
        .model(
            "理想（面積）",
            ss(8, |x, y| {
                let (qx, qy) = inv(x, y, 30.0, 1.0);
                checker(qx, qy, 4.0)
            }),
        )
        .model("タイルを最近傍で写す", tile_model(chk(), 1.0, 30.0, 1.0, Filter::Nearest))
        .model("タイルを双線形で写す", tile_model(chk(), 1.0, 30.0, 1.0, Filter::Bilinear)),
    );
    let dots = |scale: f64, n: u32| Texels::raster(n, n, scale, 8, dot);
    v.push(
        Shot::new(
            g,
            "pat-scale-up",
            "4 × 4 の円のタイルを scale(8)（タイルを描く座標系の解像度で描くか）",
            128,
            128,
            &fill(dot_tile, "patternTransform=\"scale(8)\"", 128),
        )
        .model("理想（面積）", ss(8, |x, y| dot(x / 8.0, y / 8.0)))
        .model("描く座標系の格子のタイル（32 × 32）", tile_model(dots(8.0, 32), 8.0, 0.0, 8.0, Filter::Nearest))
        .model("ユーザー単位の格子（4 × 4）を最近傍で拡大", tile_model(dots(1.0, 4), 1.0, 0.0, 8.0, Filter::Nearest))
        .model("ユーザー単位の格子（4 × 4）を双線形で拡大", tile_model(dots(1.0, 4), 1.0, 0.0, 8.0, Filter::Bilinear)),
    );
    v.push(
        Shot::new(
            g,
            "pat-rot-scale",
            "円のタイルを rotate(30) scale(3)",
            128,
            128,
            &fill(dot_tile, "patternTransform=\"rotate(30) scale(3)\"", 128),
        )
        .model(
            "理想（面積）",
            ss(8, |x, y| {
                let (qx, qy) = inv(x, y, 30.0, 3.0);
                dot(qx, qy)
            }),
        )
        .model("12 × 12 のタイルを双線形で", tile_model(dots(3.0, 12), 3.0, 30.0, 3.0, Filter::Bilinear))
        .model("12 × 12 のタイルを最近傍で", tile_model(dots(3.0, 12), 3.0, 30.0, 3.0, Filter::Nearest)),
    );
    let frac = "<pattern id=\"p\" patternUnits=\"userSpaceOnUse\" width=\"3.5\" height=\"3.5\"><rect width=\"1.75\" height=\"1.75\"/></pattern><rect width=\"100\" height=\"100\" fill=\"url(#p)\"/>";
    let fscene = |x: f64, y: f64| {
        if x.rem_euclid(3.5) < 1.75 && y.rem_euclid(3.5) < 1.75 { hex("#000000", 1.0) } else { TRANSPARENT }
    };
    let ftex = |n: u32| {
        let k = f64::from(n) / 3.5;
        Texels::raster(n, n, k, 8, fscene)
    };
    v.push(
        Shot::new(g, "pat-frac", "3.5 × 3.5 のタイル（画素に揃わない大きさ）", 100, 100, frac)
            .model("理想（面積）", ss(8, fscene))
            .model("4 × 4 に丸めたタイルを双線形で", {
                let t = ftex(4);
                Box::new(move |x, y| {
                    let k = 4.0 / 3.5;
                    round_pm(t.sample((f64::from(x) + 0.5) * k, (f64::from(y) + 0.5) * k, Filter::Bilinear, true))
                })
            })
            .model("4 × 4 に丸めたタイルを最近傍で", {
                let t = ftex(4);
                Box::new(move |x, y| {
                    let k = 4.0 / 3.5;
                    round_pm(t.sample((f64::from(x) + 0.5) * k, (f64::from(y) + 0.5) * k, Filter::Nearest, true))
                })
            }),
    );
    let off = "<pattern id=\"p\" patternUnits=\"userSpaceOnUse\" x=\"0.5\" y=\"0.25\" width=\"10\" height=\"10\"><rect width=\"5\" height=\"5\"/></pattern><rect width=\"100\" height=\"100\" fill=\"url(#p)\"/>";
    v.push(Shot::new(g, "pat-offset", "タイルの原点が半端（x=0.5・y=0.25）", 100, 100, off).model(
        "理想（面積）",
        ss(8, |x, y| {
            if (x - 0.5).rem_euclid(10.0) < 5.0 && (y - 0.25).rem_euclid(10.0) < 5.0 {
                hex("#000000", 1.0)
            } else {
                TRANSPARENT
            }
        }),
    ));
    v.push(Shot::new(
        g,
        "pat-nested-visual",
        "入れ子の pattern（外のタイルの中を内の pattern で塗る）",
        100,
        100,
        "<pattern id=\"q\" patternUnits=\"userSpaceOnUse\" width=\"2\" height=\"2\"><rect width=\"1\" height=\"1\" fill=\"#00f\"/></pattern><pattern id=\"p\" patternUnits=\"userSpaceOnUse\" width=\"20\" height=\"20\" patternTransform=\"rotate(15)\"><rect width=\"15\" height=\"15\" fill=\"url(#q)\"/></pattern><rect width=\"100\" height=\"100\" fill=\"url(#p)\"/>",
    ));
    v
}

fn mask_shots() -> Vec<Shot> {
    let g = "mask";
    let cols = ["#ff0000", "#00ff00", "#0000ff", "#808080", "#ffffff"];
    let content = |extra: &str| {
        let mut s = String::new();
        for (i, c) in cols.iter().enumerate() {
            s += &format!("<rect x=\"{}\" width=\"20\" height=\"20\" fill=\"{c}\" {extra}/>", i * 20);
        }
        s
    };
    let lum_model = |coef: [f64; 3], linear: bool| -> PixelFn {
        Box::new(move |x, _| {
            let c = hex(cols[(x / 20).min(4) as usize], 1.0);
            let ch = |v: f64| {
                let v = v / 255.0;
                if linear { if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) } } else { v }
            };
            let l = coef[0] * ch(c[0]) + coef[1] * ch(c[1]) + coef[2] * ch(c[2]);
            round_pm([0.0, 0.0, 0.0, l])
        })
    };
    let srgb = [0.2125, 0.7154, 0.0721];
    let body = |mask_attr: &str, extra: &str| {
        format!(
            "<mask id=\"m\" maskUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"100\" height=\"20\" {mask_attr}>{}</mask><rect width=\"100\" height=\"20\" mask=\"url(#m)\"/>",
            content(extra)
        )
    };
    let samples = |s: Shot| {
        s.sample("赤", 10, 10).sample("緑", 30, 10).sample("青", 50, 10).sample("灰", 70, 10).sample("白", 90, 10)
    };
    vec![
        samples(
            Shot::new(g, "mask-lum", "輝度の mask（赤・緑・青・#808080・白の上の黒）の α", 100, 20, &body("", ""))
                .model("sRGB の値に 0.2125・0.7154・0.0721", lum_model(srgb, false))
                .model("linearRGB の値に同じ係数", lum_model(srgb, true)),
        ),
        samples(
            Shot::new(
                g,
                "mask-lum-linear",
                "mask に color-interpolation=linearRGB",
                100,
                20,
                &body("color-interpolation=\"linearRGB\"", ""),
            )
            .model("sRGB の値に 0.2125・0.7154・0.0721", lum_model(srgb, false))
            .model("linearRGB の値に同じ係数", lum_model(srgb, true)),
        ),
        samples(
            Shot::new(
                g,
                "mask-alpha",
                "mask-type=alpha（中身の fill-opacity .5。色に依らず α .5）",
                100,
                20,
                &body("mask-type=\"alpha\"", "fill-opacity=\".5\""),
            )
            .model("α だけ", Box::new(|_, _| round_pm([0.0, 0.0, 0.0, 0.5]))),
        ),
        samples(
            Shot::new(
                g,
                "mask-lum-alpha",
                "輝度 × α（中身の fill-opacity .5）",
                100,
                20,
                &body("", "fill-opacity=\".5\""),
            )
            .model("sRGB の輝度 × α", {
                let m = lum_model(srgb, false);
                Box::new(move |x, y| {
                    let a = m(x, y)[3];
                    round_pm([0.0, 0.0, 0.0, f64::from(a) / 255.0 * 0.5])
                })
            }),
        ),
    ]
}

fn clip_shots() -> Vec<Shot> {
    let g = "clip";
    vec![
        Shot::new(
            g,
            "clip-edge",
            "円の clipPath で切った全面の rect の縁（同じ円を塗った絵と比べる）",
            100,
            100,
            "<clipPath id=\"c\"><circle cx=\"50.3\" cy=\"49.6\" r=\"37.3\"/></clipPath><rect width=\"100\" height=\"100\" fill=\"#008000\" clip-path=\"url(#c)\"/>",
        )
        .reference("<circle cx=\"50.3\" cy=\"49.6\" r=\"37.3\" fill=\"#008000\"/>"),
        Shot::new(
            g,
            "clip-union",
            "重なる 2 つの円の clipPath（和の縁。1 つのパスにした絵と比べる）",
            100,
            100,
            "<clipPath id=\"c\"><circle cx=\"40\" cy=\"50\" r=\"25\"/><circle cx=\"62\" cy=\"50\" r=\"25\"/></clipPath><rect width=\"100\" height=\"100\" fill=\"#008000\" clip-path=\"url(#c)\"/>",
        )
        .reference(
            "<path fill=\"#008000\" d=\"M15 50a25 25 0 1 0 50 0a25 25 0 1 0 -50 0M37 50a25 25 0 1 0 50 0a25 25 0 1 0 -50 0\"/>",
        ),
        Shot::new(
            g,
            "clip-rotated-rect",
            "回した矩形の clipPath（縁。同じ矩形を塗った絵と比べる）",
            100,
            100,
            "<clipPath id=\"c\"><rect x=\"25\" y=\"25\" width=\"50\" height=\"50\" transform=\"rotate(20 50 50)\"/></clipPath><rect width=\"100\" height=\"100\" fill=\"#008000\" clip-path=\"url(#c)\"/>",
        )
        .reference("<rect x=\"25\" y=\"25\" width=\"50\" height=\"50\" transform=\"rotate(20 50 50)\" fill=\"#008000\"/>"),
        Shot::new(
            g,
            "viewport-clip-edge",
            "入れ子の svg（x=10.5・幅 50.25）の切り取りの縁（同じ矩形で切った絵と比べる）",
            100,
            100,
            "<svg x=\"10.5\" y=\"10.25\" width=\"50.25\" height=\"60.5\"><circle cx=\"30\" cy=\"30\" r=\"40\" fill=\"#008000\"/></svg>",
        )
        .reference("<clipPath id=\"c\"><rect x=\"10.5\" y=\"10.25\" width=\"50.25\" height=\"60.5\"/></clipPath><circle cx=\"40.5\" cy=\"40.25\" r=\"40\" fill=\"#008000\" clip-path=\"url(#c)\"/>"),
    ]
}

/// 混ぜ方の式（W3C Compositing 1）。色は 0〜1。
fn blend(mode: &str, cb: [f64; 3], cs: [f64; 3]) -> [f64; 3] {
    let sep = |f: &dyn Fn(f64, f64) -> f64| [f(cb[0], cs[0]), f(cb[1], cs[1]), f(cb[2], cs[2])];
    let lum = |c: [f64; 3]| 0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2];
    let clip = |c: [f64; 3]| {
        let l = lum(c);
        let n = c[0].min(c[1]).min(c[2]);
        let x = c[0].max(c[1]).max(c[2]);
        let mut c = c;
        if n < 0.0 {
            c = c.map(|v| l + (v - l) * l / (l - n));
        }
        if x > 1.0 {
            c = c.map(|v| l + (v - l) * (1.0 - l) / (x - l));
        }
        c
    };
    let set_lum = |c: [f64; 3], l: f64| {
        let d = l - lum(c);
        clip(c.map(|v| v + d))
    };
    let sat = |c: [f64; 3]| c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2]);
    let set_sat = |c: [f64; 3], s: f64| {
        let mut idx = [0usize, 1, 2];
        idx.sort_by(|&a, &b| c[a].total_cmp(&c[b]));
        let (mn, md, mx) = (idx[0], idx[1], idx[2]);
        let mut out = [0.0; 3];
        if c[mx] > c[mn] {
            out[md] = (c[md] - c[mn]) * s / (c[mx] - c[mn]);
            out[mx] = s;
        }
        out
    };
    match mode {
        "normal" => cs,
        "multiply" => sep(&|b, s| b * s),
        "screen" => sep(&|b, s| b + s - b * s),
        "overlay" => sep(&|b, s| hard_light(s, b)),
        "darken" => sep(&|b, s| b.min(s)),
        "lighten" => sep(&|b, s| b.max(s)),
        "color-dodge" => sep(&|b, s| {
            if b == 0.0 {
                0.0
            } else if s >= 1.0 {
                1.0
            } else {
                (b / (1.0 - s)).min(1.0)
            }
        }),
        "color-burn" => sep(&|b, s| {
            if b >= 1.0 {
                1.0
            } else if s <= 0.0 {
                0.0
            } else {
                1.0 - ((1.0 - b) / s).min(1.0)
            }
        }),
        "hard-light" => sep(&|b, s| hard_light(b, s)),
        "soft-light" => sep(&|b, s| {
            if s <= 0.5 {
                b - (1.0 - 2.0 * s) * b * (1.0 - b)
            } else {
                let d = if b <= 0.25 { ((16.0 * b - 12.0) * b + 4.0) * b } else { b.sqrt() };
                b + (2.0 * s - 1.0) * (d - b)
            }
        }),
        "difference" => sep(&|b, s| (b - s).abs()),
        "exclusion" => sep(&|b, s| b + s - 2.0 * b * s),
        "hue" => set_lum(set_sat(cs, sat(cb)), lum(cb)),
        "saturation" => set_lum(set_sat(cb, sat(cs)), lum(cb)),
        "color" => set_lum(cs, lum(cb)),
        "luminosity" => set_lum(cb, lum(cs)),
        _ => cs,
    }
}

fn hard_light(b: f64, s: f64) -> f64 {
    if s <= 0.5 {
        b * 2.0 * s
    } else {
        let t = 2.0 * s - 1.0;
        b + t - b * t
    }
}

const BLEND_MODES: [&str; 16] = [
    "normal",
    "multiply",
    "screen",
    "overlay",
    "darken",
    "lighten",
    "color-dodge",
    "color-burn",
    "hard-light",
    "soft-light",
    "difference",
    "exclusion",
    "hue",
    "saturation",
    "color",
    "luminosity",
];

fn blend_shots() -> Vec<Shot> {
    let g = "不透明度と混ぜ方";
    let back = [("#ff8040", 1.0), ("#2060c0", 1.0), ("#80ff80", 0.5), ("#000000", 0.0)];
    let src = [("#40c0ff", 1.0), ("#ffff00", 1.0), ("#c04080", 0.5), ("#808080", 0.75)];
    let mut v = vec![
        Shot::new(g, "opacity-half", "g の opacity .5（緑の rect）", 40, 40, "<g opacity=\".5\"><rect width=\"40\" height=\"40\" fill=\"#00ff00\"/></g>")
            .model("α 128（四捨五入）", Box::new(|_, _| [0, 128, 0, 128]))
            .model("α 127（切り捨て）", Box::new(|_, _| [0, 127, 0, 127]))
            .sample("真ん中", 20, 20),
        Shot::new(g, "opacity-nested", "入れ子の opacity .5 × .5", 40, 40, "<g opacity=\".5\"><g opacity=\".5\"><rect width=\"40\" height=\"40\" fill=\"#00ff00\"/></g></g>")
            .model("α 64", Box::new(|_, _| [0, 64, 0, 64]))
            .model("α 63", Box::new(|_, _| [0, 63, 0, 63]))
            .sample("真ん中", 20, 20),
        Shot::new(
            g,
            "opacity-fill-stroke",
            "塗りと線のあるパスの opacity .5（層に描けば、線の内側の半分は線だけの色）",
            100,
            100,
            "<rect x=\"20\" y=\"20\" width=\"60\" height=\"60\" fill=\"#00ff00\" stroke=\"#0000ff\" stroke-width=\"20\" opacity=\".5\"/>",
        )
        .sample("線の内側（塗りの上）", 25, 50)
        .sample("線の外側", 15, 50)
        .sample("塗り", 50, 50),
        Shot::new(
            g,
            "opacity-single",
            "塗りだけの円の opacity .5（fill-opacity .5 で描いた絵と比べる。層を作らずに α を掛けるか）",
            100,
            100,
            "<circle cx=\"50.3\" cy=\"49.7\" r=\"37.3\" fill=\"#00ff00\" opacity=\".5\"/>",
        )
        .reference("<circle cx=\"50.3\" cy=\"49.7\" r=\"37.3\" fill=\"#00ff00\" fill-opacity=\".5\"/>"),
        Shot::new(
            g,
            "opacity-overlap",
            "g の opacity .5 の中の重なる 2 つの円（層：重なりも 1 度）",
            100,
            100,
            "<g opacity=\".5\"><circle cx=\"40\" cy=\"50\" r=\"25\" fill=\"#00ff00\"/><circle cx=\"60\" cy=\"50\" r=\"25\" fill=\"#0000ff\"/></g>",
        )
        .sample("重なり", 50, 50)
        .sample("左", 25, 50),
    ];
    for mode in BLEND_MODES {
        let mut body = String::new();
        for (i, (c, a)) in back.iter().enumerate() {
            body += &format!("<rect x=\"{}\" width=\"20\" height=\"80\" fill=\"{c}\" fill-opacity=\"{a}\"/>", i * 20);
        }
        for (j, (c, a)) in src.iter().enumerate() {
            body += &format!(
                "<rect y=\"{}\" width=\"80\" height=\"20\" fill=\"{c}\" fill-opacity=\"{a}\" style=\"mix-blend-mode:{mode}\"/>",
                j * 20
            );
        }
        let name: &'static str = Box::leak(format!("blend-{mode}").into_boxed_str());
        let what: &'static str =
            Box::leak(format!("mix-blend-mode: {mode}（4 色の地 × 4 色の上。半透明を含む）").into_boxed_str());
        let model = move |round: bool| -> PixelFn {
            Box::new(move |x, y| {
                let b = hex(back[(x / 20).min(3) as usize].0, back[(x / 20).min(3) as usize].1);
                let s = hex(src[(y / 20).min(3) as usize].0, src[(y / 20).min(3) as usize].1);
                let (ab, as_) = (b[3], s[3]);
                let cb = [b[0] / 255.0, b[1] / 255.0, b[2] / 255.0];
                let cs = [s[0] / 255.0, s[1] / 255.0, s[2] / 255.0];
                let bl = blend(mode, cb, cs);
                let ao = as_ + ab * (1.0 - as_);
                let co: Vec<f64> = (0..3)
                    .map(|k| (as_ * (1.0 - ab) * cs[k] + as_ * ab * bl[k] + (1.0 - as_) * ab * cb[k]) * 255.0)
                    .collect();
                let p = [co[0], co[1], co[2], ao];
                if round { round_pm(p) } else { crate::probe_m3::floor_pm(p) }
            })
        };
        v.push(
            Shot::new(g, name, what, 80, 80, &body)
                .model("式（四捨五入）", model(true))
                .model("式（切り捨て）", model(false)),
        );
    }
    v
}

fn marker_shots() -> Vec<Shot> {
    let g = "marker";
    let arrow = "<marker id=\"m\" viewBox=\"0 0 10 10\" refX=\"5\" refY=\"5\" markerWidth=\"6\" markerHeight=\"6\" orient=\"ORIENT\"><path d=\"M0 0L10 5L0 10z\" fill=\"#c00\"/></marker>";
    let with = |orient: &str, shape: &str| format!("{}{shape}", arrow.replace("ORIENT", orient));
    let line = "fill=\"none\" stroke=\"#000\" stroke-width=\"2\" marker-start=\"url(#m)\" marker-mid=\"url(#m)\" marker-end=\"url(#m)\"";
    let cases: Vec<(&'static str, &'static str, String)> = vec![
        ("marker-orient-auto", "orient=auto（折れ線の頂点は前後の向きの二等分）", with("auto", &format!("<polyline points=\"10,80 30,20 50,70 70,30 90,60\" {line}/>"))),
        ("marker-start-reverse", "orient=auto-start-reverse", with("auto-start-reverse", &format!("<polyline points=\"10,50 50,20 90,50\" {line}/>"))),
        ("marker-angle", "orient=45", with("45", &format!("<polyline points=\"10,50 50,20 90,50\" {line}/>"))),
        ("marker-curve", "3 次曲線の頂点（向きは接線）", with("auto", &format!("<path d=\"M10 80C20 10 40 10 50 50S80 90 90 20\" {line}/>"))),
        ("marker-arc", "弧の頂点", with("auto", &format!("<path d=\"M10 50A20 20 0 0 1 50 50A20 30 0 0 0 90 50\" {line}/>"))),
        ("marker-zero-length", "長さ 0 の区間を含む（向きを前後の区間から）", with("auto", &format!("<path d=\"M10 50L10 50L50 20L50 20L90 50\" {line}/>"))),
        ("marker-closed", "閉じた部分パスの頭と尻（向きは最後と最初の区間の二等分）", with("auto", &format!("<path d=\"M20 20L80 20L50 80z\" {line}/>"))),
        ("marker-subpaths", "部分パスが 2 つ（M の頂点の mid）", with("auto", &format!("<path d=\"M10 20L40 20L40 50M60 50L90 50L90 80\" {line}/>"))),
        ("marker-units-user", "markerUnits=userSpaceOnUse（線の太さを掛けない）", "<marker id=\"m\" viewBox=\"0 0 10 10\" refX=\"5\" refY=\"5\" markerUnits=\"userSpaceOnUse\" markerWidth=\"12\" markerHeight=\"12\" orient=\"auto\"><path d=\"M0 0L10 5L0 10z\" fill=\"#c00\"/></marker><polyline points=\"10,50 50,20 90,50\" fill=\"none\" stroke=\"#000\" stroke-width=\"6\" marker-mid=\"url(#m)\"/>".to_string()),
        ("marker-stroke-width", "markerUnits=strokeWidth（線の太さ 4 を掛ける）", with("auto", "<polyline points=\"10,50 50,20 90,50\" fill=\"none\" stroke=\"#000\" stroke-width=\"4\" marker-mid=\"url(#m)\"/>")),
        ("marker-viewbox-par", "viewBox と preserveAspectRatio=xMinYMin slice", "<marker id=\"m\" viewBox=\"0 0 20 10\" refX=\"0\" refY=\"0\" markerWidth=\"10\" markerHeight=\"10\" preserveAspectRatio=\"xMinYMin slice\" orient=\"0\"><rect width=\"20\" height=\"10\" fill=\"#c00\"/><rect width=\"10\" height=\"10\" fill=\"#00c\"/></marker><polyline points=\"20,50 50,50 80,50\" fill=\"none\" stroke=\"#000\" stroke-width=\"2\" marker-mid=\"url(#m)\"/>".into()),
        ("marker-overflow", "marker の箱の外の中身（既定 hidden で切る・visible で切らない）", "<marker id=\"m\" markerWidth=\"4\" markerHeight=\"4\" refX=\"2\" refY=\"2\" markerUnits=\"userSpaceOnUse\"><circle cx=\"2\" cy=\"2\" r=\"8\" fill=\"#c00\"/></marker><marker id=\"v\" markerWidth=\"4\" markerHeight=\"4\" refX=\"2\" refY=\"2\" markerUnits=\"userSpaceOnUse\" overflow=\"visible\"><circle cx=\"2\" cy=\"2\" r=\"8\" fill=\"#00c\"/></marker><line x1=\"25\" y1=\"50\" x2=\"75\" y2=\"50\" stroke=\"#000\" marker-start=\"url(#m)\" marker-end=\"url(#v)\"/>".into()),
        ("marker-context", "context-fill・context-stroke", "<marker id=\"m\" viewBox=\"0 0 10 10\" refX=\"5\" refY=\"5\" markerWidth=\"8\" markerHeight=\"8\"><circle cx=\"5\" cy=\"5\" r=\"4\" fill=\"context-stroke\" stroke=\"context-fill\" stroke-width=\"2\"/></marker><polyline points=\"10,50 50,20 90,50\" fill=\"#ff0\" stroke=\"#00c\" stroke-width=\"2\" marker-start=\"url(#m)\" marker-mid=\"url(#m)\" marker-end=\"url(#m)\"/>".into()),
        ("marker-on-rect", "rect の marker（SVG 2・resvg は描き、Chrome は描かない。ADR-87 (3)）", with("auto", &format!("<rect x=\"20\" y=\"20\" width=\"60\" height=\"60\" {line}/>"))),
        ("marker-polygon", "polygon の頭と尻（閉じた形）", with("auto", &format!("<polygon points=\"20,20 80,20 50,80\" {line}/>"))),
        ("marker-css", "CSS の marker のまとめ", with("auto", "<polyline points=\"10,50 50,20 90,50\" fill=\"none\" stroke=\"#000\" stroke-width=\"2\" style=\"marker:url(#m)\"/>")),
        ("marker-refx-keyword", "refX=center・refY=center（SVG 2 の言葉）", "<marker id=\"m\" viewBox=\"0 0 10 10\" refX=\"center\" refY=\"center\" markerWidth=\"10\" markerHeight=\"10\"><rect width=\"10\" height=\"10\" fill=\"#c00\"/></marker><polyline points=\"20,50 50,50 80,50\" fill=\"none\" stroke=\"#000\" marker-mid=\"url(#m)\"/>".into()),
    ];
    cases.into_iter().map(|(name, what, body)| Shot::new(g, name, what, 100, 100, &body)).collect()
}

/// 画像の試しの 4 × 4 の画素（乗算しない）。
fn tex4() -> Vec<[u8; 4]> {
    let c = [
        [255, 0, 0, 255],
        [0, 255, 0, 255],
        [0, 0, 255, 255],
        [255, 255, 255, 255],
        [0, 0, 0, 255],
        [255, 255, 0, 255],
        [0, 255, 255, 255],
        [255, 0, 255, 128],
    ];
    (0..16).map(|i| c[(i * 5 + i / 4) % 8]).collect()
}

/// 縮める試しの 64 × 64 の画素（決まった模様）。
fn tex64() -> Vec<[u8; 4]> {
    (0..64 * 64)
        .map(|i| {
            let (x, y) = (i % 64, i / 64);
            let v = ((x * 37 + y * 91 + x * y * 7) % 256) as u8;
            let w = (((x / 4) + (y / 4)) % 2 * 255) as u8;
            [v, w, 255 - v, 255]
        })
        .collect()
}

fn image_shots() -> Vec<Shot> {
    let g = "画像";
    let t4 = tex4();
    let url4 = png_data_url(4, 4, &t4);
    let t64 = tex64();
    let url64 = png_data_url(64, 64, &t64);
    let up = |name: &'static str, what: &'static str, rendering: &str| {
        let body =
            format!("<image width=\"100\" height=\"100\" preserveAspectRatio=\"none\" {rendering} href=\"{url4}\"/>");
        let tex = |f: Filter| -> PixelFn {
            let t = Texels::from_straight(4, 4, &tex4());
            Box::new(move |x, y| {
                let k = 4.0 / 100.0;
                round_pm(t.sample((f64::from(x) + 0.5) * k, (f64::from(y) + 0.5) * k, f, false))
            })
        };
        Shot::new(g, name, what, 100, 100, &body)
            .model("最近傍", tex(Filter::Nearest))
            .model("双線形", tex(Filter::Bilinear))
            .model("双線形（重み 1/16）", tex(Filter::Bilinear16))
            .model("双 3 次（Mitchell 1/3・1/3）", tex(Filter::Bicubic(1.0 / 3.0, 1.0 / 3.0)))
            .model("双 3 次（Catmull-Rom）", tex(Filter::Bicubic(0.0, 0.5)))
    };
    let down = |name: &'static str, what: &'static str, n: u32| {
        let body = format!("<image width=\"{n}\" height=\"{n}\" preserveAspectRatio=\"none\" href=\"{url64}\"/>");
        let k = 64.0 / f64::from(n);
        let tex = |f: Filter| -> PixelFn {
            let t = Texels::from_straight(64, 64, &tex64());
            Box::new(move |x, y| round_pm(t.sample((f64::from(x) + 0.5) * k, (f64::from(y) + 0.5) * k, f, false)))
        };
        let area: PixelFn = {
            let t = Texels::from_straight(64, 64, &tex64());
            Box::new(move |x, y| {
                let (x, y) = (f64::from(x), f64::from(y));
                round_pm(t.area(x * k, y * k, (x + 1.0) * k, (y + 1.0) * k))
            })
        };
        // 縮める比が 1/2 以下なら 2 × 2 の平均の段（mipmap）を選び、その段から 1/16 の重みの双線形で写す
        let mip: PixelFn = {
            let mut t = Texels::from_straight(64, 64, &tex64());
            let mut kk = k;
            while kk >= 2.0 {
                t = t.half();
                kk /= 2.0;
            }
            Box::new(move |x, y| {
                round_pm(t.sample((f64::from(x) + 0.5) * kk, (f64::from(y) + 0.5) * kk, Filter::Bilinear16, false))
            })
        };
        Shot::new(g, name, what, n, n, &body)
            .model("面積の平均", area)
            .model("段を選んで 1/16 の双線形", mip)
            .model("双線形", tex(Filter::Bilinear))
            .model("双線形（重み 1/16）", tex(Filter::Bilinear16))
            .model("最近傍", tex(Filter::Nearest))
            .model("双 3 次（Mitchell）", tex(Filter::Bicubic(1.0 / 3.0, 1.0 / 3.0)))
    };
    let rot = format!(
        "<image x=\"10\" y=\"10\" width=\"80\" height=\"80\" preserveAspectRatio=\"none\" transform=\"rotate(30 50 50)\" href=\"{url4}\"/>"
    );
    let mut v = vec![
        up("img-up-auto", "4 × 4 を 100 × 100 に拡大（image-rendering の既定）", ""),
        up("img-up-pixelated", "image-rendering=pixelated（CSS）", "style=\"image-rendering:pixelated\""),
        up("img-up-optimizespeed", "image-rendering=optimizeSpeed", "image-rendering=\"optimizeSpeed\""),
        up("img-up-crisp", "image-rendering=crisp-edges（CSS）", "style=\"image-rendering:crisp-edges\""),
        up("img-up-quality", "image-rendering=optimizeQuality", "image-rendering=\"optimizeQuality\""),
        up(
            "img-up-webkit-contrast",
            "image-rendering=-webkit-optimize-contrast（CSS）",
            "style=\"image-rendering:-webkit-optimize-contrast\"",
        ),
        down("img-down-quarter", "64 × 64 を 16 × 16 に縮める", 16),
        down("img-down-half", "64 × 64 を 32 × 32 に縮める", 32),
        down("img-down-odd", "64 × 64 を 24 × 24 に縮める（整数でない比）", 24),
        down("img-down-slight", "64 × 64 を 56 × 56 に縮める（少しだけ）", 56),
        Shot::new(g, "img-rotate", "4 × 4 を 80 × 80 にして rotate(30)", 100, 100, &rot),
    ];
    for (name, what, par, w, h) in [
        ("img-par-meet", "preserveAspectRatio=xMidYMid meet（横長の枠に正方形）", "xMidYMid meet", 100, 50),
        ("img-par-slice", "preserveAspectRatio=xMaxYMax slice", "xMaxYMax slice", 100, 50),
        ("img-par-none", "preserveAspectRatio=none", "none", 100, 50),
    ] {
        let body = format!(
            "<image x=\"0\" y=\"0\" width=\"{w}\" height=\"{h}\" preserveAspectRatio=\"{par}\" style=\"image-rendering:pixelated\" href=\"{url4}\"/>"
        );
        v.push(Shot::new(g, name, what, 100, 100, &body));
    }
    v.push(Shot::new(
        g,
        "img-auto-size",
        "幅・高さを書かない image（画像の大きさ 4 × 4）",
        100,
        100,
        &format!("<image x=\"10\" y=\"10\" href=\"{url4}\"/>"),
    ));
    v.push(Shot::new(
        g,
        "img-opacity",
        "image の opacity .5",
        100,
        100,
        &format!("<image width=\"100\" height=\"100\" opacity=\".5\" style=\"image-rendering:pixelated\" preserveAspectRatio=\"none\" href=\"{url4}\"/>"),
    ));
    v
}

fn hair_shots() -> Vec<Shot> {
    let g = "細い線";
    let lines: Vec<((f64, f64), (f64, f64))> = vec![
        ((5.3, 8.4), (95.6, 8.4)),
        ((5.3, 20.2), (95.1, 24.9)),
        ((5.0, 32.0), (60.0, 63.7)),
        ((64.2, 33.1), (95.0, 64.0)),
        ((10.0, 70.3), (30.0, 97.0)),
        ((50.5, 70.0), (50.5, 97.0)),
        ((70.2, 70.0), (73.0, 97.0)),
    ];
    let body = |width: &str| {
        lines
            .iter()
            .map(|((a, b), (c, d))| {
                format!("<line x1=\"{a}\" y1=\"{b}\" x2=\"{c}\" y2=\"{d}\" stroke=\"#000\" stroke-width=\"{width}\"/>")
            })
            .collect::<String>()
    };
    let black = hex("#000000", 1.0);
    // 要素ごとに描くので、区間どうしは重ねるだけ（候補は区間を順に重ねる）
    let mut v = vec![
        Shot::new(
            g,
            "hair-angles",
            "太さ 1 の線（水平・ゆるい傾き・30° ほど・45°・急・垂直・ほぼ垂直）",
            100,
            100,
            &body("1"),
        )
        .model("主軸の列ごとの標本", hairline(100, 100, lines.clone(), black, 1.0)),
        Shot::new(g, "hair-half", "太さ 0.5 の線", 100, 100, &body("0.5"))
            .model("主軸の列ごとの標本 × 0.5", hairline(100, 100, lines.clone(), black, 0.5)),
    ];
    let poly: Vec<(f64, f64)> = vec![(10.0, 90.0), (30.3, 10.2), (50.1, 90.0), (70.6, 10.4), (90.0, 90.0)];
    let segs: Vec<_> = poly.windows(2).map(|w| (w[0], w[1])).collect();
    v.push(
        Shot::new(
            g,
            "hair-polyline",
            "太さ 1 の折れ線（鋭い継ぎ目）",
            100,
            100,
            "<polyline points=\"10,90 30.3,10.2 50.1,90 70.6,10.4 90,90\" fill=\"none\" stroke=\"#000\"/>",
        )
        .model("区間を順に重ねる", hairline(100, 100, segs, black, 1.0)),
    );
    v.push(
        Shot::new(
            g,
            "hair-overlap",
            "1 つのパスで同じ所を往復する線（M10 50.3 L90 50.3 L10 50.3）と交わる 2 本",
            100,
            100,
            "<path d=\"M10 50.3L90 50.3L10 50.3M20 10L80 90M80 10L20 90\" fill=\"none\" stroke=\"#000\"/>",
        )
        .model(
            "区間を順に重ねる",
            hairline(
                100,
                100,
                vec![
                    ((10.0, 50.3), (90.0, 50.3)),
                    ((90.0, 50.3), (10.0, 50.3)),
                    ((20.0, 10.0), (80.0, 90.0)),
                    ((80.0, 10.0), (20.0, 90.0)),
                ],
                black,
                1.0,
            ),
        ),
    );
    let mut zig = String::from("M5 50");
    let mut zsegs = Vec::new();
    let mut last = (5.0, 50.0);
    for i in 1..=60 {
        let p = (5.0 + f64::from(i) * 1.5, if i % 2 == 0 { 50.0 } else { 30.0 });
        zig += &format!("L{} {}", p.0, p.1);
        zsegs.push((last, p));
        last = p;
    }
    v.push(
        Shot::new(
            g,
            "hair-dense",
            "密な折れ線（60 区間）",
            100,
            100,
            &format!("<path d=\"{zig}\" fill=\"none\" stroke=\"#000\"/>"),
        )
        .model("区間を順に重ねる", hairline(100, 100, zsegs, black, 1.0)),
    );
    v.push(Shot::new(
        g,
        "hair-caps-dash",
        "細い線の round の端・square の端・破線",
        100,
        100,
        "<line x1=\"20\" y1=\"20.5\" x2=\"80\" y2=\"20.5\" stroke=\"#000\" stroke-width=\".8\" stroke-linecap=\"round\"/><line x1=\"20\" y1=\"40.5\" x2=\"80\" y2=\"40.5\" stroke=\"#000\" stroke-width=\".8\" stroke-linecap=\"square\"/><line x1=\"20\" y1=\"60.5\" x2=\"80\" y2=\"75\" stroke=\"#000\" stroke-dasharray=\"4 2\"/><path d=\"M20 90.5h0M40 90.5h0\" stroke=\"#000\" stroke-width=\".8\" stroke-linecap=\"round\"/>",
    ));
    v
}

fn css_shots() -> Vec<Shot> {
    let g = "CSS";
    let green = "<rect width=\"100\" height=\"100\" fill=\"#0a0\"/>";
    let cases: Vec<(&'static str, &'static str, String)> = vec![
        ("css-3d-perspective", "perspective(200px) rotateY(45deg)（遠近のある変形を Chrome がどう潰すか）", "<rect x=\"20\" y=\"20\" width=\"60\" height=\"60\" fill=\"#0a0\" style=\"transform:perspective(200px) rotateY(45deg);transform-origin:50px 50px\"/>".into()),
        ("css-3d-rotatex", "rotateX(60deg)（縦が cos 60 倍）", "<rect x=\"20\" y=\"20\" width=\"60\" height=\"60\" fill=\"#0a0\" style=\"transform:rotateX(60deg);transform-origin:50px 50px\"/>".into()),
        ("css-3d-matrix3d", "matrix3d（2 次元の 6 項と z の項）", "<rect x=\"20\" y=\"20\" width=\"60\" height=\"60\" fill=\"#0a0\" style=\"transform:matrix3d(1,0.2,0,0, 0.1,1,0,0, 0,0,1,0, 5,10,30,1)\"/>".into()),
        ("transform-box-stroke", "transform-box: stroke-box（太さ 20 の線の箱が原点）", "<rect x=\"30\" y=\"30\" width=\"40\" height=\"20\" fill=\"#0a0\" stroke=\"#06c\" stroke-width=\"20\" stroke-opacity=\".5\" style=\"transform-box:stroke-box;transform-origin:0 0;transform:rotate(20deg)\"/>".into()),
        ("box-border", "根の border: 6px solid（Chrome の絵）", format!("<style>svg{{border:6px solid #c00}}</style>{green}")),
        ("box-padding", "根の padding: 10px", format!("<style>svg{{padding:10px}}</style>{green}")),
        ("box-margin", "根の margin: 10px", format!("<style>svg{{margin:10px}}</style>{green}")),
        ("box-radius", "根の border-radius: 30px", format!("<style>svg{{border-radius:30px}}</style>{green}")),
        ("box-shadow", "根の box-shadow: inset 0 0 10px #000", format!("<style>svg{{box-shadow:inset 0 0 10px #000}}</style>{green}")),
        ("box-outline", "rect の outline: 3px solid #c00", "<rect x=\"20\" y=\"20\" width=\"60\" height=\"60\" fill=\"#0a0\" style=\"outline:3px solid #c00\"/>".into()),
        ("box-position", "根の position: relative; left: 20px", format!("<style>svg{{position:relative;left:20px}}</style>{green}")),
    ];
    cases.into_iter().map(|(name, what, body)| Shot::new(g, name, what, 100, 100, &body)).collect()
}

pub(crate) fn shots() -> Vec<Shot> {
    let mut v = grad_shots();
    v.extend(pattern_shots());
    v.extend(mask_shots());
    v.extend(clip_shots());
    v.extend(blend_shots());
    v.extend(marker_shots());
    v.extend(image_shots());
    v.extend(hair_shots());
    v.extend(css_shots());
    v
}

// ---- 点の試し ----

/// 赤い全面の上に中身を描き、点が `yes` なら効く。
fn on_red(group: &'static str, name: &'static str, what: &'static str, body: &str, point: (u32, u32)) -> Probe {
    Probe {
        group,
        name,
        what,
        body: svg(&format!("<rect width=\"100\" height=\"100\" fill=\"red\"/>\n{body}")),
        yes: GREEN,
        no: RED,
        point,
    }
}

/// 効けば背景（赤）が見える点の試し。
fn shows_red(group: &'static str, name: &'static str, what: &'static str, body: &str, point: (u32, u32)) -> Probe {
    let mut p = on_red(group, name, what, body, point);
    p.yes = RED;
    p.no = GREEN;
    p
}

fn yes_no(mut p: Probe, yes: [u8; 3], no: [u8; 3]) -> Probe {
    p.yes = yes;
    p.no = no;
    p
}

pub(crate) fn points() -> Vec<Probe> {
    let gr = "グラデーション";
    let pa = "pattern";
    let ma = "mask";
    let cl = "clip";
    let is = "隔てた群（isolation）";
    let sh = "影の木の照合";
    let cs = "CSS";
    let full = "width=\"100\" height=\"100\"";
    let g_green = "<linearGradient id=\"g\"><stop offset=\"0\" stop-color=\"green\"/></linearGradient>";
    let mut v = vec![
        on_red(
            gr,
            "grad-one-stop",
            "stop が 1 つなら単色",
            &format!("{g_green}<rect {full} fill=\"url(#g)\"/>"),
            (50, 50),
        ),
        shows_red(
            gr,
            "grad-no-stop",
            "stop がなければ塗らない",
            &format!("<linearGradient id=\"g\"/><rect {full} fill=\"url(#g) green\"/>"),
            (50, 50),
        ),
        on_red(
            gr,
            "grad-obb-zero-fallback",
            "objectBoundingBox の箱の高さが 0（水平の線）なら代わりの色",
            &format!(
                "{g_green}<line x1=\"10\" y1=\"50\" x2=\"90\" y2=\"50\" stroke=\"url(#g) green\" stroke-width=\"20\"/>"
            ),
            (50, 50),
        ),
        shows_red(
            gr,
            "grad-obb-zero-none",
            "同じ形で代わりの色なし（2 つの stop。塗らない）",
            "<linearGradient id=\"g\"><stop offset=\"0\" stop-color=\"green\"/><stop offset=\"1\" stop-color=\"green\"/></linearGradient><line x1=\"10\" y1=\"50\" x2=\"90\" y2=\"50\" stroke=\"url(#g)\" stroke-width=\"20\"/>",
            (50, 50),
        ),
        shows_red(
            gr,
            "grad-singular",
            "gradientTransform=scale(0)（逆にできない）なら塗らない",
            &format!(
                "<linearGradient id=\"g\" gradientTransform=\"scale(0)\"><stop offset=\"0\" stop-color=\"green\"/><stop offset=\"1\" stop-color=\"blue\"/></linearGradient><rect {full} fill=\"url(#g)\"/>"
            ),
            (50, 50),
        ),
        on_red(
            gr,
            "grad-href-stops",
            "href の先の stop を使う",
            &format!("{g_green}<linearGradient id=\"h\" href=\"#g\" x2=\"0.5\"/><rect {full} fill=\"url(#h)\"/>"),
            (50, 50),
        ),
        on_red(
            gr,
            "grad-href-attrs",
            "href の先の属性（gradientUnits・x2）を受け継ぐ（左半分が緑）",
            "<linearGradient id=\"g\" gradientUnits=\"userSpaceOnUse\" x1=\"0\" x2=\"100\"/><linearGradient id=\"h\" href=\"#g\"><stop offset=\".5\" stop-color=\"green\"/><stop offset=\".5\" stop-color=\"blue\"/></linearGradient><rect width=\"100\" height=\"100\" fill=\"url(#h)\"/>",
            (25, 50),
        ),
        on_red(
            gr,
            "grad-href-radial-linear",
            "radialGradient が linearGradient の stop を受け継ぐ",
            &format!("{g_green}<radialGradient id=\"h\" href=\"#g\"/><rect {full} fill=\"url(#h)\"/>"),
            (50, 50),
        ),
        shows_red(
            gr,
            "paint-missing",
            "見つからない参照で代わりの色なし（塗らない）",
            &format!("<rect {full} fill=\"url(#nope)\"/>"),
            (50, 50),
        ),
        on_red(
            gr,
            "paint-missing-fallback",
            "見つからない参照の代わりの色",
            &format!("<rect {full} fill=\"url(#nope) green\"/>"),
            (50, 50),
        ),
        on_red(
            gr,
            "paint-wrong-type-fallback",
            "種類の違う参照先（rect）の代わりの色",
            &format!("<rect id=\"x\" width=\"1\" height=\"1\" fill=\"none\"/><rect {full} fill=\"url(#x) green\"/>"),
            (50, 50),
        ),
        on_red(
            pa,
            "pat-nested",
            "入れ子の pattern（中身を別の pattern で塗る）",
            "<pattern id=\"q\" patternUnits=\"userSpaceOnUse\" width=\"10\" height=\"10\"><rect width=\"10\" height=\"10\" fill=\"green\"/></pattern><pattern id=\"p\" patternUnits=\"userSpaceOnUse\" width=\"100\" height=\"100\"><rect width=\"100\" height=\"100\" fill=\"url(#q)\"/></pattern><rect width=\"100\" height=\"100\" fill=\"url(#p)\"/>",
            (50, 50),
        ),
        on_red(
            pa,
            "pat-viewbox",
            "pattern の viewBox（0 0 1 1 の中身をタイルいっぱいに）",
            "<pattern id=\"p\" patternUnits=\"userSpaceOnUse\" width=\"100\" height=\"100\" viewBox=\"0 0 1 1\"><rect width=\"1\" height=\"1\" fill=\"green\"/></pattern><rect width=\"100\" height=\"100\" fill=\"url(#p)\"/>",
            (80, 80),
        ),
        shows_red(
            pa,
            "pat-overflow",
            "タイルの外の中身は描かない（overflow=visible でも。中身はタイルの左の外だけ）",
            "<pattern id=\"p\" patternUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"40\" height=\"100\" overflow=\"visible\"><rect x=\"-20\" width=\"20\" height=\"100\" fill=\"green\"/></pattern><rect width=\"100\" height=\"100\" fill=\"url(#p)\"/>",
            (30, 50),
        ),
        on_red(
            pa,
            "pat-obb",
            "patternUnits の既定（objectBoundingBox）で幅 .5（タイルは箱の半分）",
            "<pattern id=\"p\" width=\".5\" height=\".5\"><rect width=\"50\" height=\"50\" fill=\"green\"/></pattern><rect width=\"100\" height=\"100\" fill=\"url(#p)\"/>",
            (75, 75),
        ),
        on_red(
            pa,
            "pat-content-obb",
            "patternContentUnits=objectBoundingBox（中身の 1 は箱の大きさ）",
            "<pattern id=\"p\" width=\"1\" height=\"1\" patternContentUnits=\"objectBoundingBox\"><rect width=\"1\" height=\"1\" fill=\"green\"/></pattern><rect width=\"100\" height=\"100\" fill=\"url(#p)\"/>",
            (80, 80),
        ),
        on_red(
            pa,
            "pat-href-children",
            "href の先の中身を使う（自分は属性だけ）",
            "<pattern id=\"p\" patternUnits=\"userSpaceOnUse\" width=\"10\" height=\"10\"><rect width=\"10\" height=\"10\" fill=\"green\"/></pattern><pattern id=\"q\" href=\"#p\" width=\"20\"/><rect width=\"100\" height=\"100\" fill=\"url(#q)\"/>",
            (5, 5),
        ),
        shows_red(
            pa,
            "pat-zero-size",
            "幅 0 の pattern は塗らない（代わりの色なし）",
            "<pattern id=\"p\" patternUnits=\"userSpaceOnUse\" width=\"0\" height=\"10\"><rect width=\"10\" height=\"10\" fill=\"green\"/></pattern><rect width=\"100\" height=\"100\" fill=\"url(#p)\"/>",
            (50, 50),
        ),
        on_red(
            pa,
            "pat-zero-size-fallback",
            "幅 0 の pattern で代わりの色",
            "<pattern id=\"p\" patternUnits=\"userSpaceOnUse\" width=\"0\" height=\"10\"/><rect width=\"100\" height=\"100\" fill=\"url(#p) green\"/>",
            (50, 50),
        ),
        shows_red(
            ma,
            "mask-region-default",
            "maskUnits の既定（箱の −10%〜120%）の外は消える",
            "<mask id=\"m\"><rect x=\"-100\" y=\"-100\" width=\"300\" height=\"300\" fill=\"white\"/></mask><rect x=\"20\" y=\"20\" width=\"60\" height=\"60\" fill=\"green\" stroke=\"green\" stroke-width=\"30\" mask=\"url(#m)\"/>",
            (8, 50),
        ),
        shows_red(
            ma,
            "mask-userspace-region",
            "maskUnits=userSpaceOnUse の領域（幅 50）の外は消える",
            "<mask id=\"m\" maskUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"50\" height=\"100\"><rect width=\"100\" height=\"100\" fill=\"white\"/></mask><rect width=\"100\" height=\"100\" fill=\"green\" mask=\"url(#m)\"/>",
            (75, 50),
        ),
        shows_red(
            ma,
            "mask-content-obb",
            "maskContentUnits=objectBoundingBox（中身の幅 .5 で右半分は消える）",
            "<mask id=\"m\" maskContentUnits=\"objectBoundingBox\"><rect width=\".5\" height=\"1\" fill=\"white\"/></mask><rect width=\"100\" height=\"100\" fill=\"green\" mask=\"url(#m)\"/>",
            (75, 50),
        ),
        shows_red(
            ma,
            "mask-on-mask",
            "mask の上の mask（内の mask で右半分が消える）",
            "<mask id=\"n\" maskUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"100\" height=\"100\"><rect width=\"50\" height=\"100\" fill=\"white\"/></mask><mask id=\"m\" maskUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"100\" height=\"100\" mask=\"url(#n)\"><rect width=\"100\" height=\"100\" fill=\"white\"/></mask><rect width=\"100\" height=\"100\" fill=\"green\" mask=\"url(#m)\"/>",
            (75, 50),
        ),
        on_red(
            ma,
            "mask-missing",
            "見つからない mask の参照（描くか）",
            "<rect width=\"100\" height=\"100\" fill=\"green\" mask=\"url(#nope)\"/>",
            (50, 50),
        ),
        shows_red(
            ma,
            "mask-css-url",
            "CSS の mask: url(#m)（左半分だけ残る）",
            "<mask id=\"m\" maskUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"100\" height=\"100\"><rect width=\"50\" height=\"100\" fill=\"white\"/></mask><rect width=\"100\" height=\"100\" fill=\"green\" style=\"mask:url(#m)\"/>",
            (75, 50),
        ),
        shows_red(
            ma,
            "mask-webkit",
            "CSS の -webkit-mask: url(#m)",
            "<mask id=\"m\" maskUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"100\" height=\"100\"><rect width=\"50\" height=\"100\" fill=\"white\"/></mask><rect width=\"100\" height=\"100\" fill=\"green\" style=\"-webkit-mask:url(#m)\"/>",
            (75, 50),
        ),
        shows_red(
            ma,
            "mask-image-url",
            "CSS の mask-image: url(#m)",
            "<mask id=\"m\" maskUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"100\" height=\"100\"><rect width=\"50\" height=\"100\" fill=\"white\"/></mask><rect width=\"100\" height=\"100\" fill=\"green\" style=\"mask-image:url(#m)\"/>",
            (75, 50),
        ),
        shows_red(
            cl,
            "clip-evenodd",
            "clip-rule=evenodd の子（真ん中が穴）",
            "<clipPath id=\"c\"><path clip-rule=\"evenodd\" d=\"M10 10H90V90H10zM30 30H70V70H30z\"/></clipPath><rect width=\"100\" height=\"100\" fill=\"green\" clip-path=\"url(#c)\"/>",
            (50, 50),
        ),
        shows_red(
            cl,
            "clip-nested",
            "clipPath への clip-path（交わり：右半分が消える）",
            "<clipPath id=\"d\"><rect width=\"50\" height=\"100\"/></clipPath><clipPath id=\"c\" clip-path=\"url(#d)\"><rect width=\"100\" height=\"100\"/></clipPath><rect width=\"100\" height=\"100\" fill=\"green\" clip-path=\"url(#c)\"/>",
            (75, 50),
        ),
        shows_red(
            cl,
            "clip-child-clip",
            "clipPath の子の clip-path",
            "<clipPath id=\"d\"><rect width=\"50\" height=\"100\"/></clipPath><clipPath id=\"c\"><rect width=\"100\" height=\"100\" clip-path=\"url(#d)\"/></clipPath><rect width=\"100\" height=\"100\" fill=\"green\" clip-path=\"url(#c)\"/>",
            (75, 50),
        ),
        shows_red(
            cl,
            "clip-obb",
            "clipPathUnits=objectBoundingBox（.5 の幅）",
            "<clipPath id=\"c\" clipPathUnits=\"objectBoundingBox\"><rect width=\".5\" height=\"1\"/></clipPath><rect width=\"100\" height=\"100\" fill=\"green\" clip-path=\"url(#c)\"/>",
            (75, 50),
        ),
        shows_red(
            cl,
            "clip-use",
            "clipPath の中の use",
            "<defs><rect id=\"r\" width=\"50\" height=\"100\"/></defs><clipPath id=\"c\"><use href=\"#r\"/></clipPath><rect width=\"100\" height=\"100\" fill=\"green\" clip-path=\"url(#c)\"/>",
            (75, 50),
        ),
        on_red(
            cl,
            "clip-missing",
            "見つからない clip-path の参照（描くか）",
            "<rect width=\"100\" height=\"100\" fill=\"green\" clip-path=\"url(#nope)\"/>",
            (50, 50),
        ),
        shows_red(
            cl,
            "clip-stroke-ignored",
            "clipPath の子の線は切り取りに入らない",
            "<clipPath id=\"c\"><rect width=\"40\" height=\"100\" stroke=\"black\" stroke-width=\"40\"/></clipPath><rect width=\"100\" height=\"100\" fill=\"green\" clip-path=\"url(#c)\"/>",
            (55, 50),
        ),
        on_red(
            cl,
            "clip-opacity-ignored",
            "clipPath の子の opacity 0 は切り取りに効かない（残る）",
            "<clipPath id=\"c\"><rect width=\"100\" height=\"100\" opacity=\"0\"/></clipPath><rect width=\"100\" height=\"100\" fill=\"green\" clip-path=\"url(#c)\"/>",
            (50, 50),
        ),
        shows_red(
            cl,
            "clip-hidden-child",
            "visibility=hidden の子は切り取りに入らない",
            "<clipPath id=\"c\"><rect width=\"50\" height=\"100\"/><rect x=\"50\" width=\"50\" height=\"100\" visibility=\"hidden\"/></clipPath><rect width=\"100\" height=\"100\" fill=\"green\" clip-path=\"url(#c)\"/>",
            (75, 50),
        ),
        shows_red(
            cl,
            "clip-group-child",
            "clipPath の子の g は使わない（SVG 1.1。Chrome は？）",
            "<clipPath id=\"c\"><rect width=\"50\" height=\"100\"/><g><rect x=\"50\" width=\"50\" height=\"100\"/></g></clipPath><rect width=\"100\" height=\"100\" fill=\"green\" clip-path=\"url(#c)\"/>",
            (75, 50),
        ),
        shows_red(
            cl,
            "clip-css-circle",
            "CSS の clip-path: circle(20px at 50px 50px)（角は消える）",
            "<rect width=\"100\" height=\"100\" fill=\"green\" style=\"clip-path:circle(20px at 50px 50px)\"/>",
            (10, 10),
        ),
        on_red(
            cl,
            "clip-css-circle-in",
            "同じ形の真ん中は残る",
            "<rect width=\"100\" height=\"100\" fill=\"green\" style=\"clip-path:circle(20px at 50px 50px)\"/>",
            (50, 50),
        ),
        shows_red(
            cl,
            "clip-css-inset",
            "clip-path: inset(10px 50px 10px 10px)",
            "<rect width=\"100\" height=\"100\" fill=\"green\" style=\"clip-path:inset(10px 50px 10px 10px)\"/>",
            (75, 50),
        ),
        shows_red(
            cl,
            "clip-css-polygon",
            "clip-path: polygon(0 0,50px 0,50px 100px,0 100px)",
            "<rect width=\"100\" height=\"100\" fill=\"green\" style=\"clip-path:polygon(0 0,50px 0,50px 100px,0 100px)\"/>",
            (75, 50),
        ),
        shows_red(
            cl,
            "clip-css-path",
            "clip-path: path(\"M0 0H50V100H0z\")",
            "<rect width=\"100\" height=\"100\" fill=\"green\" style=\"clip-path:path('M0 0H50V100H0z')\"/>",
            (75, 50),
        ),
        shows_red(
            cl,
            "clip-css-xywh",
            "clip-path: xywh(0 0 50px 100px)",
            "<rect width=\"100\" height=\"100\" fill=\"green\" style=\"clip-path:xywh(0 0 50px 100px)\"/>",
            (75, 50),
        ),
        shows_red(
            cl,
            "clip-css-shape",
            "clip-path: shape(from 0 0, hline to 50px, vline to 100px, hline to 0, close)",
            "<rect width=\"100\" height=\"100\" fill=\"green\" style=\"clip-path:shape(from 0 0, hline to 50px, vline to 100px, hline to 0, close)\"/>",
            (75, 50),
        ),
        shows_red(
            cl,
            "clip-css-percent-box",
            "clip-path: inset(0 50% 0 0)（% は fill-box。rect が 50..100 なら 75 は消える）",
            "<rect x=\"50\" width=\"50\" height=\"100\" fill=\"green\" style=\"clip-path:inset(0 50% 0 0)\"/><rect width=\"50\" height=\"100\" fill=\"green\"/>",
            (80, 50),
        ),
        shows_red(
            cl,
            "clip-css-view-box",
            "clip-path: inset(0 50% 0 0) view-box（% は表示の領域）",
            "<rect x=\"0\" width=\"100\" height=\"100\" fill=\"green\" style=\"clip-path:inset(0 50% 0 0) view-box\"/>",
            (75, 50),
        ),
    ];
    // 隔てた群：赤の上の g の中で multiply。隔てていれば緑のまま、隔てていなければ赤 × 緑で黒
    let iso = |name: &'static str, what: &'static str, attrs: &str, wrap: (&str, &str)| {
        yes_no(
            on_red(
                is,
                name,
                what,
                &format!(
                    "{}<g {attrs}><rect width=\"100\" height=\"100\" fill=\"#00ff00\" style=\"mix-blend-mode:multiply\"/></g>{}",
                    wrap.0, wrap.1
                ),
                (50, 50),
            ),
            LIME,
            BLACK,
        )
    };
    v.extend([
        iso("iso-plain", "ふつうの g（隔てない：黒）", "", ("", "")),
        iso("iso-opacity", "opacity .99 の g", "opacity=\".99\"", ("", "")),
        iso("iso-isolate", "isolation: isolate の g", "style=\"isolation:isolate\"", ("", "")),
        iso("iso-clip", "clip-path の g", "clip-path=\"url(#c)\"", ("<clipPath id=\"c\"><rect width=\"100\" height=\"100\"/></clipPath>", "")),
        iso("iso-mask", "mask の g", "mask=\"url(#m)\"", ("<mask id=\"m\" maskUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"100\" height=\"100\"><rect width=\"100\" height=\"100\" fill=\"white\"/></mask>", "")),
        iso("iso-transform", "transform の g", "transform=\"translate(0 0)\"", ("", "")),
        iso("iso-filter", "filter の g（M4）", "filter=\"url(#f)\"", ("<filter id=\"f\"><feOffset/></filter>", "")),
        iso("iso-blend-normal", "mix-blend-mode: normal を書いた g", "style=\"mix-blend-mode:normal\"", ("", "")),
        iso("iso-nested-svg", "入れ子の svg の中", "", ("<svg width=\"100\" height=\"100\">", "</svg>")),
        iso("iso-use", "use の中身", "", ("<defs><g id=\"u\"><rect width=\"100\" height=\"100\" fill=\"#00ff00\" style=\"mix-blend-mode:multiply\"/></g></defs><use href=\"#u\"/><g style=\"display:none\">", "</g>")),
    ]);
    v.push(yes_no(
        Probe {
            group: is,
            name: "iso-root-background",
            what: "根の background-color（赤）と、いちばん上の要素の multiply（背景も地にすれば黒）",
            body: svg("<style>svg{background-color:#ff0000}</style><rect width=\"100\" height=\"100\" fill=\"#00ff00\" style=\"mix-blend-mode:multiply\"/>"),
            yes: LIME,
            no: BLACK,
            point: (50, 50),
        },
        LIME,
        BLACK,
    ));
    // 影の木の照合（ADR-102 (3)）：Chrome と同じなら緑
    let shadow = |name: &'static str, what: &'static str, css: &str, defs: &str, use_href: &str| {
        on_red(sh, name, what, &format!("<style>{css}</style><defs>{defs}</defs><use href=\"{use_href}\"/>"), (50, 50))
    };
    let rr = |fill: &str| format!("<rect id=\"r\" width=\"100\" height=\"100\" fill=\"{fill}\"/>");
    v.extend([
        shadow("use-shadow-desc", "svg rect は use の中身に当たらない", "svg rect{fill:red}", &rr("green"), "#r"),
        shadow("use-shadow-child", "defs > rect は当たらない", "defs > rect{fill:red}", &rr("green"), "#r"),
        shadow("use-shadow-root", ":root rect は当たらない", ":root rect{fill:red}", &rr("green"), "#r"),
        shadow("use-shadow-id", "#r は当たる", "#r{fill:green}", &rr("red"), "#r"),
        shadow("use-shadow-type", "rect は当たる", "rect{fill:green}", &rr("red"), "#r"),
        shadow(
            "use-shadow-firstchild",
            "参照先は影の根のただ 1 つの子（:first-child に当たるか）",
            "rect:first-child{fill:green}",
            &format!("<circle r=\"1\"/>{}", rr("red")),
            "#r",
        ),
        shadow(
            "use-shadow-onlychild",
            ":only-child に当たるか",
            "rect:only-child{fill:green}",
            &format!("<circle r=\"1\"/>{}", rr("red")),
            "#r",
        ),
        shadow(
            "use-shadow-not-child",
            ":not(defs) > rect（親が要素でないので当たらない？）",
            ":not(defs) > rect{fill:green}",
            &rr("red"),
            "#r",
        ),
        shadow(
            "use-shadow-inner",
            "#g > rect は写した g の中で当たる",
            "#g > rect{fill:green}",
            &format!("<g id=\"g\">{}</g>", rr("red")),
            "#g",
        ),
        shadow(
            "use-shadow-inner-desc",
            "svg #g rect は当たらない",
            "svg #g rect{fill:red}",
            &format!("<g id=\"g\">{}</g>", rr("green")),
            "#g",
        ),
        shadow(
            "use-shadow-sibling",
            "circle + rect は写した g の中で当たる",
            "circle + rect{fill:green}",
            &format!("<g id=\"g\"><circle r=\"1\"/>{}</g>", rr("red")),
            "#g",
        ),
        shadow(
            "use-shadow-symbol-svg",
            "symbol は影の木で svg になる（svg > rect に当たるか）",
            "svg > rect{fill:green}",
            &format!("<symbol id=\"s\">{}</symbol>", rr("red")),
            "#s",
        ),
        shadow(
            "use-shadow-symbol",
            "symbol > rect に当たるか",
            "symbol > rect{fill:green}",
            &format!("<symbol id=\"s\">{}</symbol>", rr("red")),
            "#s",
        ),
        shadow(
            "use-shadow-nested",
            "use の中の use の中身に外の g の規則は当たらない",
            "#g rect{fill:red}",
            &format!("{}<g id=\"g\"><use href=\"#r\"/></g>", rr("green")),
            "#g",
        ),
        shadow(
            "use-shadow-use-attr",
            "use の属性の規則（[data-x] rect）は中身に当たらない",
            "[data-x] rect{fill:red}",
            &rr("green"),
            "#r",
        ),
    ]);
    // CSS の変形・display・論理の大きさ
    v.extend([
        on_red(cs, "css-translate", "translate: 50px 50px", "<rect width=\"50\" height=\"50\" fill=\"green\" style=\"translate:50px 50px\"/>", (75, 75)),
        on_red(cs, "css-rotate", "rotate: 90deg（原点 0 0）", "<rect y=\"-50\" width=\"50\" height=\"50\" fill=\"green\" style=\"rotate:90deg;transform-origin:0 0\"/>", (25, 25)),
        on_red(cs, "css-scale", "scale: 2", "<rect width=\"25\" height=\"25\" fill=\"green\" style=\"scale:2;transform-origin:0 0\"/>", (40, 40)),
        on_red(cs, "css-order", "translate → rotate → scale → transform の順（translate: 50px 50px; rotate: 90deg）", "<rect y=\"-20\" width=\"20\" height=\"20\" fill=\"green\" style=\"translate:50px 50px;rotate:90deg;transform-origin:0 0\"/>", (60, 60)),
        on_red(cs, "css-indiv-and-transform", "translate と transform を両方（足し合う）", "<rect width=\"20\" height=\"20\" fill=\"green\" style=\"translate:40px 0;transform:translate(10px,40px)\"/>", (60, 50)),
        on_red(cs, "css-3d-rotatey", "rotateY(60deg) は横が cos 60 倍（左半分は残る）", "<rect width=\"100\" height=\"100\" fill=\"green\" style=\"transform:rotateY(60deg);transform-origin:0 0\"/>", (25, 50)),
        shows_red(cs, "css-3d-rotatey-right", "同じ形の右半分は消える", "<rect width=\"100\" height=\"100\" fill=\"green\" style=\"transform:rotateY(60deg);transform-origin:0 0\"/>", (75, 50)),
        on_red(cs, "css-3d-translatez", "translateZ(50px) は平らな絵を変えない", "<rect width=\"100\" height=\"100\" fill=\"green\" style=\"transform:translateZ(50px)\"/>", (95, 95)),
        on_red(cs, "css-3d-persp-translatez", "perspective(100px) translateZ(50px)（遠近を写せば 2 倍。右下は描く）", "<rect width=\"50\" height=\"50\" fill=\"green\" style=\"transform:perspective(100px) translateZ(50px);transform-origin:0 0\"/>", (75, 75)),
        on_red(cs, "transform-box-fill", "transform-box: fill-box（原点は図形の箱の左上）", "<rect x=\"20\" y=\"40\" width=\"60\" height=\"20\" fill=\"green\" style=\"transform-box:fill-box;transform-origin:0 0;transform:rotate(90deg)\"/>", (10, 70)),
        on_red(cs, "transform-box-content", "transform-box: content-box（fill-box と同じ）", "<rect x=\"20\" y=\"40\" width=\"60\" height=\"20\" fill=\"green\" style=\"transform-box:content-box;transform-origin:0 0;transform:rotate(90deg)\"/>", (10, 70)),
        on_red(cs, "transform-box-view", "transform-box: view-box と % の原点（50% 50% は表示の領域の真ん中）", "<rect x=\"0\" y=\"0\" width=\"50\" height=\"50\" fill=\"green\" style=\"transform-box:view-box;transform-origin:50% 50%;transform:rotate(180deg)\"/>", (75, 75)),
        on_red(cs, "transform-box-g", "g の transform-box: fill-box（子の箱の和）", "<g style=\"transform-box:fill-box;transform-origin:0 0;transform:rotate(90deg)\"><rect x=\"20\" y=\"40\" width=\"60\" height=\"20\" fill=\"green\"/></g>", (10, 70)),
        on_red(cs, "display-contents-g", "g の display: contents（子は描く？）", "<g style=\"display:contents\"><rect width=\"100\" height=\"100\" fill=\"green\"/></g>", (50, 50)),
        shows_red(cs, "display-contents-rect", "rect の display: contents（none と同じ？）", "<rect width=\"100\" height=\"100\" fill=\"green\" style=\"display:contents\"/>", (50, 50)),
        on_red(cs, "display-contents-use", "use の display: contents", "<defs><rect id=\"r\" width=\"100\" height=\"100\" fill=\"green\"/></defs><use href=\"#r\" style=\"display:contents\"/>", (50, 50)),
        on_red(cs, "display-contents-svg", "入れ子の svg の display: contents", "<svg style=\"display:contents\"><rect width=\"100\" height=\"100\" fill=\"green\"/></svg>", (50, 50)),
        on_red(cs, "display-contents-a", "a の display: contents", "<a style=\"display:contents\"><rect width=\"100\" height=\"100\" fill=\"green\"/></a>", (50, 50)),
        on_red(cs, "rect-inline-size", "rect の inline-size: 100px（width がない）", "<rect height=\"100\" fill=\"green\" style=\"inline-size:100px\"/>", (90, 50)),
        on_red(cs, "rect-block-size", "rect の block-size: 100px（height がない）", "<rect width=\"100\" fill=\"green\" style=\"block-size:100px\"/>", (50, 90)),
    ]);
    v
}
