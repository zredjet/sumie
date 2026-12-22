//! 照明（feDiffuseLighting・feSpecularLighting）の式の試験（M4 の単位 E2d。ADR-215）：計画の表（単位・変形・色・指数・円錐・
//! あふれる値）・1 画素の端の形（触れる光・真下の光・正でない定数・丸め）・枠の内の読み・払いと長さの上限。

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::float_cmp,
    reason = "試験"
)]

use super::*;
use crate::cancel::Never;
use crate::error::Stage;

/// 照明 1 つの filter を持つ木（`el` は要素の名前の頭：Diffuse か Specular）。
fn tree(el: &str, attrs: &str, light: &str) -> Tree {
    let src = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"8\" height=\"8\"><filter id=\"f\">\
         <fe{el}Lighting {attrs}>{light}</fe{el}Lighting></filter><rect width=\"4\" height=\"4\" filter=\"url(#f)\"/></svg>"
    );
    let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
    d.build(&crate::fuzzing::fuzz_resources(), &Never).unwrap()
}

/// 変形 `[a, d, e, f]` と単位の箱の座標系。
fn cx([a, d, e, f]: [f64; 4], unit: [f64; 4]) -> PrimCx {
    let m = crate::geom::Transform { a, b: 0.0, c: 0.0, d, e, f };
    PrimCx { m, ms: [a.abs(), d.abs()], unit, region: [0.0; 4], sub: None }
}

const ONE: [f64; 4] = [1.0, 1.0, 0.0, 0.0];
const USER: [f64; 4] = [0.0, 0.0, 1.0, 1.0];

/// 木のプリミティブ 0 の形と計画の表（光源がなければ形は決まらない）。払いは [`table_work`] の内で、長さは [`table_len`]。
fn plan_of(t: &Tree, cx: &PrimCx, linear: bool) -> (PlanPrim, Option<Vec<f32>>) {
    let mut q = super::super::PRIM_ZERO;
    q.linear = u8::from(linear);
    let p = t.prims.as_slice()[0];
    shape(&p, &[], cx, &mut q);
    if q.kind != K_LIGHT {
        return (q, None);
    }
    let b = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let mut out = MVec::with_capacity(&b, 1 + TABLE).unwrap();
    out.push(7.0f32).unwrap();
    let before = b.work();
    let ok = build(t, &q, cx, &mut out, &b).unwrap();
    assert!(b.work() - before <= table_work(&q));
    let v = out.as_slice().to_vec();
    assert_eq!(v[0], 7.0);
    assert_eq!(v.len() as u64, if ok { 1 + table_len(&q) } else { 1 });
    (q, ok.then(|| v[1..].to_vec()))
}

fn table_at(el: &str, attrs: &str, light: &str, cx: &PrimCx) -> Vec<f32> {
    plan_of(&tree(el, attrs, light), cx, false).1.unwrap()
}

const SPOT: &str = "<feSpotLight x=\"1\" y=\"2\" z=\"3\" pointsAtX=\"1\" pointsAtY=\"2\" pointsAtZ=\"-7\" ";

/// 変形と単位（ADR-215 (5)）：x・y は変形で写し、z と surfaceScale は横と縦の倍率の平均（符号つき）。objectBoundingBox は x・y を
/// 箱へ写し、z に箱の対角線 / √2 を掛ける（surfaceScale は箱では変えない）。遠い光の向きは軸ごとに掛けて正規化する。
#[test]
fn tables_follow_the_transform_and_the_units() {
    let point = "<fePointLight x=\"10\" y=\"20\" z=\"30\"/>";
    let t = |c: PrimCx| table_at("Diffuse", "surfaceScale=\"4\"", point, &c);
    let head = |v: &[f32]| (v[0], [v[6], v[7], v[8]]);
    assert_eq!(head(&t(cx(ONE, USER))), (4.0, [10.0, 20.0, 30.0]));
    assert_eq!(head(&t(cx([2.0, 2.0, 5.0, -1.0], USER))), (8.0, [25.0, 39.0, 60.0]));
    assert_eq!(head(&t(cx([3.0, 1.0, 0.0, 0.0], USER))), (8.0, [30.0, 20.0, 60.0]));
    assert_eq!(head(&t(cx([-1.0, 1.0, 64.0, 0.0], USER))), (0.0, [54.0, 20.0, 0.0]));
    assert_eq!(head(&t(cx([-1.0, -1.0, 64.0, 40.0], USER))), (-4.0, [54.0, 20.0, -30.0]));
    // 箱 (100, 50) の 30 × 40：z の単位は √((900 + 1600) / 2)
    let v = t(cx(ONE, [100.0, 50.0, 30.0, 40.0]));
    assert_eq!(head(&v), (4.0, [400.0, 850.0, (30.0 * 1250f64.sqrt()) as f32]));
    // 遠い光
    let far = |c: PrimCx| {
        let v = table_at("Diffuse", "", "<feDistantLight azimuth=\"0\" elevation=\"45\"/>", &c);
        [v[6], v[7], v[8]]
    };
    let near = |a: [f32; 3], b: [f64; 3]| a.iter().zip(b).all(|(x, y)| (f64::from(*x) - y).abs() < 1e-6);
    let h = 0.5f64.sqrt();
    assert!(near(far(cx(ONE, USER)), [h, 0.0, h]));
    assert!(near(far(cx([3.0, 1.0, 9.0, 9.0], USER)), [3.0 / 13f64.sqrt(), 0.0, 2.0 / 13f64.sqrt()]));
    assert!(near(far(cx([-1.0, 1.0, 9.0, 9.0], USER)), [-1.0, 0.0, 0.0]));
}

/// 定数・指数・円錐：指数は 1〜128 に切り、負の diffuseConstant は 0、円錐は角の大きさで、0・書かない・90 度からは真横まで。
#[test]
fn tables_clamp_the_constants() {
    let c = cx(ONE, USER);
    let far = "<feDistantLight/>";
    for (v, want) in [("0.2", 1.0), ("-5", 1.0), ("2.5", 2.5), ("128", 128.0), ("1e9", 128.0), ("x", 1.0)] {
        assert_eq!(table_at("Specular", &format!("specularExponent=\"{v}\""), far, &c)[2], want, "{v}");
        let s = table_at("Diffuse", "", &format!("{SPOT} specularExponent=\"{v}\"/>"), &c);
        assert_eq!(s[13], want, "{v}");
        // 向きは真下
        assert_eq!(s[9..12], [0.0, 0.0, -1.0]);
    }
    assert_eq!(table_at("Diffuse", "diffuseConstant=\"-2\"", far, &c)[1], 0.0);
    assert_eq!(table_at("Specular", "specularConstant=\"-2\"", far, &c)[1], -2.0);
    let cones =
        [("0", 0.0), ("60", 0.5), ("-60", 0.5), ("90", 0.0), ("-100", 0.0), ("170", 0.0), ("400", 0.0), ("x", 0.0)];
    for (v, want) in cones {
        let s = table_at("Diffuse", "", &format!("{SPOT} limitingConeAngle=\"{v}\"/>"), &c);
        assert!((s[12] - want).abs() < 1e-7, "{v}：{}", s[12]);
    }
    assert_eq!(table_at("Diffuse", "", &format!("{SPOT}/>"), &c)[12], 0.0);
}

/// 高さ（surfaceScale）か点光源の位置が f32 をあふれる鏡面（ADR-215 (7)）：遠い光と点光源は、どの画素も光が真下から当たる画素と
/// 同じ（光の色の 3 成分がどれも 0 でなければ白、どれかが 0 なら透明。正でない定数の黒が先）。スポットと拡散は光らない。
#[test]
fn overflowing_surfaces_follow_the_blind_pixels() {
    let c = cx([2.0, 2.0, 0.0, 0.0], USER);
    let far = "<feDistantLight azimuth=\"30\" elevation=\"45\"/>";
    let spot = format!("{SPOT}/>");
    let at = |el: &str, attrs: &str, light: &str| {
        let (q, v) = plan_of(&tree(el, attrs, light), &c, false);
        let k = Lamp::new(&q, &v.unwrap()).unwrap();
        let px = k.pixel(3, 2, [0.5, -2.0], 0.3);
        assert_eq!(k.pixel(-900, 7, [0.0; 2], 1.0), px, "{el} {attrs} {light}");
        px
    };
    for (attrs, light) in [
        ("surfaceScale=\"3e38\"", far),
        ("surfaceScale=\"-3e38\"", far),
        ("surfaceScale=\"3e38\"", "<fePointLight x=\"5\"/>"),
        ("", "<fePointLight x=\"3e38\"/>"),
        ("", "<fePointLight y=\"-3e38\"/>"),
        ("", "<fePointLight z=\"3e38\"/>"),
    ] {
        assert_eq!(at("Specular", attrs, light), [255; 4], "{attrs} {light}");
        assert_eq!(at("Specular", &format!("{attrs} lighting-color=\"#010203\""), light), [255; 4]);
        assert_eq!(at("Specular", &format!("{attrs} lighting-color=\"#0f0\""), light), [0; 4]);
        assert_eq!(at("Specular", &format!("{attrs} specularConstant=\"0\""), light), [0, 0, 0, 255]);
        assert_eq!(at("Diffuse", attrs, light), [0, 0, 0, 255], "{attrs} {light}");
    }
    assert_eq!(at("Specular", "surfaceScale=\"3e38\"", &spot), [0; 4]);
    assert_eq!(at("Diffuse", "surfaceScale=\"3e38\"", &spot), [0, 0, 0, 255]);
}

/// 色：自分の空間の 8 ビット（linearRGB は線形の 8 ビットに丸めてから使う）。高さがあふれる面の色は 0。
#[test]
fn tables_round_the_color_in_their_space() {
    let t = tree("Diffuse", "lighting-color=\"rgb(255,100,1)\"", "<feDistantLight/>");
    let col = |linear: bool, c: &PrimCx| {
        let v = plan_of(&t, c, linear).1.unwrap();
        [v[3], v[4], v[5]].map(|c| (c * 255.0).round())
    };
    assert_eq!(col(false, &cx(ONE, USER)), [255.0, 100.0, 1.0]);
    // 100 は線形で 32.5…、1 は 0.08
    assert_eq!(col(true, &cx(ONE, USER)), [255.0, 32.0, 0.0]);
    let big = tree("Diffuse", "surfaceScale=\"3e38\"", "<feDistantLight/>");
    let v = plan_of(&big, &cx([2.0, 2.0, 0.0, 0.0], USER), false).1.unwrap();
    assert_eq!([v[0], v[3], v[4], v[5]], [f32::MAX, 0.0, 0.0, 0.0]);
}

/// 光源がなければ形は決まらず（透明）、スポットの pointsAt − 位置が f32 をあふれれば表を作らない。ほかの極端な値の表は、どの欄も
/// 有限。
#[test]
fn tables_are_finite_or_absent() {
    let c = cx(ONE, USER);
    let (q, v) = plan_of(&tree("Diffuse", "", ""), &c, false);
    assert!(q.kind != K_LIGHT && v.is_none());
    let over = tree("Diffuse", "", "<feSpotLight y=\"-3e38\" pointsAtY=\"3e38\"/>");
    assert!(plan_of(&over, &c, false).1.is_none());
    const V: [&str; 8] = ["0", "3.4e38", "-3.4e38", "1e-45", "-1e19", "1e30", "0.5", "-7"];
    for n in 0..512usize {
        let v = |k: usize| V[(n / 8usize.pow(k as u32 % 3) + k) % 8];
        for light in [
            format!("<feDistantLight azimuth=\"{}\" elevation=\"{}\"/>", v(0), v(1)),
            format!("<fePointLight x=\"{}\" y=\"{}\" z=\"{}\"/>", v(0), v(1), v(2)),
            format!(
                "<feSpotLight x=\"{}\" y=\"{}\" z=\"{}\" pointsAtX=\"{}\" pointsAtZ=\"{}\" limitingConeAngle=\"{}\"/>",
                v(0),
                v(1),
                v(2),
                v(3),
                v(4),
                v(5)
            ),
        ] {
            let t = tree("Specular", &format!("surfaceScale=\"{}\" specularConstant=\"{}\"", v(2), v(1)), &light);
            for m in [ONE, [1e6, -1e-6, 1e9, 0.0], [-3.0, 3.0, 0.0, 0.0]] {
                for unit in [USER, [1e9, 0.0, 1e12, 1e-9]] {
                    if let Some(v) = plan_of(&t, &cx(m, unit), false).1 {
                        assert!(v.iter().all(|x| x.is_finite()), "{v:?}");
                    }
                }
            }
        }
    }
}

/// 向きの正規化は、長さの 2 乗が f32 で 0 か ∞ なら None、ほかは長さ 1。
#[test]
fn unit_vectors_never_blow_up() {
    assert_eq!(unit([0.0; 3]), None);
    assert_eq!(unit([1e-23, 0.0, 0.0]), None);
    assert_eq!(unit([1.9e19, 0.0, 0.0]), None);
    assert_eq!(unit([f64::from(f32::MAX); 3]), None);
    for v in [[1e-22, 0.0, 0.0], [1.8e19, 0.0, 0.0], [3.0, -4.0, 12.0], [1e-20, 1e10, -1e-3]] {
        let u = unit(v).unwrap();
        assert!((dot(u, u) - 1.0).abs() < 1e-12, "{v:?}");
    }
}

fn lamp(el: &str, attrs: &str, light: &str) -> Lamp {
    let (q, v) = plan_of(&tree(el, attrs, light), &cx(ONE, USER), false);
    Lamp::new(&q, &v.unwrap()).unwrap()
}

/// 1 画素の端の形（ADR-215 (2)(7)）：平らな面の真上の光・ちょうど半分の丸め・点光源が面に触れる・光が真下から・スポットの裏。
#[test]
fn pixels_follow_the_edge_rules() {
    let up = "<feDistantLight elevation=\"90\"/>";
    assert_eq!(lamp("Diffuse", "lighting-color=\"#c86432\"", up).pixel(0, 0, [0.0; 2], 1.0), [200, 100, 50, 255]);
    assert_eq!(lamp("Diffuse", "diffuseConstant=\"9\"", up).pixel(0, 0, [0.0; 2], 1.0), [255; 4]);
    // ちょうど半分は偶数へ（255 × 0.5 = 127.5 → 128、1 × 0.5 → 0、3 × 0.5 → 2）
    let half = lamp("Diffuse", "diffuseConstant=\".5\" lighting-color=\"rgb(255,1,3)\"", up);
    assert_eq!(half.pixel(0, 0, [0.0; 2], 0.0), [128, 0, 2, 255]);
    // 鏡面の α は 3 成分の最大
    assert_eq!(lamp("Specular", "lighting-color=\"#c86432\"", up).pixel(0, 0, [0.0; 2], 0.0), [200, 100, 50, 200]);
    // 正でない鏡面の定数は不透明な黒。黒い光は透明
    assert_eq!(lamp("Specular", "specularConstant=\"0\"", up).pixel(0, 0, [0.0; 2], 0.0), [0, 0, 0, 255]);
    assert_eq!(lamp("Specular", "lighting-color=\"#000\"", up).pixel(0, 0, [0.0; 2], 0.0), [0; 4]);
    // 面に触れる点光源・真下からの光（H の長さ 0）：色のどれも 0 でなければ白、どれかが 0 なら透明。拡散は黒
    let touch = "<fePointLight x=\"3.5\" y=\"2.5\" z=\"4\"/>";
    let below = "<fePointLight x=\"3.5\" y=\"2.5\" z=\"-4\"/>";
    for light in [touch, below, "<feDistantLight elevation=\"-90\"/>"] {
        let at = |col: &str| {
            lamp("Specular", &format!("surfaceScale=\"4\" lighting-color=\"{col}\""), light).pixel(3, 2, [0.0; 2], 1.0)
        };
        let far = light.contains("Distant");
        if !far {
            assert_eq!((at("#010203"), at("#f00")), ([255; 4], [0; 4]), "{light}");
        }
        assert_eq!(lamp("Diffuse", "surfaceScale=\"4\"", light).pixel(3, 2, [0.0; 2], 1.0), [0, 0, 0, 255], "{light}");
    }
    // スポットの裏（光と逆の向き）と円錐の外は、拡散なら黒、鏡面なら透明
    let back = "<feSpotLight x=\"0\" y=\"0\" z=\"9\" pointsAtX=\"0\" pointsAtY=\"0\" pointsAtZ=\"20\"/>";
    let out = "<feSpotLight x=\"0\" y=\"0\" z=\"9\" limitingConeAngle=\"5\"/>";
    for light in [back, out] {
        assert_eq!(lamp("Diffuse", "", light).pixel(30, 30, [0.0; 2], 0.0), [0, 0, 0, 255]);
        assert_eq!(lamp("Specular", "", light).pixel(30, 30, [0.0; 2], 0.0), [0; 4]);
    }
}

/// 面の読み（[`Heights`]）：枠の内の画素を照らすとき、枠の外は端の画素のくり返し、枠の内で写した箱の外は 0。枠の外の画素を
/// 照らすとき（軸ごとに）はくり返さず、枠の外は 0。素朴な読みと、枠と箱の小さな形の総当たりで同じ。
#[test]
fn heights_repeat_the_frame_and_read_zero_outside_the_copy() {
    let a = |x: i64, y: i64| (x * 37 + y * 91 + 1000) as u8;
    let bx = |x0: i64, y0: i64, w: i64, h: i64| PixelBox { x0, y0, x1: x0 + w, y1: y0 + h };
    for n in 0..256i64 {
        let frame = bx(-2 + n % 2, 1, 1 + n / 2 % 4, 1 + n / 8 % 3);
        let m = meet(bx(-3 + n / 24 % 3, n / 72 % 2, 3, 2 + n / 144), frame);
        let m = if m.is_empty() { PixelBox::EMPTY } else { m };
        let mid: Vec<u8> = (m.y0..m.y1).flat_map(|y| (m.x0..m.x1).flat_map(move |x| [9, 9, 9, a(x, y)])).collect();
        let hs = Heights { mid: &mid, m, frame };
        for y in frame.y0 - 2..frame.y1 + 2 {
            let rows = hs.rows(y);
            for (x, d) in (frame.x0 - 3..frame.x1 + 3).flat_map(|x| [(x, -1), (x, 0), (x, 1)]) {
                let got = hs.column(&rows, x, d);
                for (k, g) in got.iter().enumerate() {
                    let on = x >= frame.x0 && x < frame.x1;
                    let px = if on { (x + d).clamp(frame.x0, frame.x1 - 1) } else { x + d };
                    let row = y - 1 + k as i64;
                    let held = y >= frame.y0 && y < frame.y1;
                    let py = if held { row.clamp(frame.y0, frame.y1 - 1) } else { row };
                    let inside = px >= m.x0 && px < m.x1 && py >= m.y0 && py < m.y1;
                    assert_eq!(*g, if inside { i32::from(a(px, py)) } else { 0 }, "{n} ({x} {d}, {y}) {k}");
                }
            }
        }
    }
}
