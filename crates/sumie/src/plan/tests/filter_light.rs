//! 照明（feDiffuseLighting・feSpecularLighting。M4 の単位 E2d。ADR-215）を、読む → 木 → 計画 → 描く の全体で確かめる：Chrome 159 の
//! 出力との照らし、素朴な f64 の式との一致、法線の枠と決まった色の決め、壊れた値と光源の欠け、描く段までの確かめ
//! （`fuzzing::render_ops`：形の約束・見積もり ≥ 実際・範囲の一致）、表と手間の見積もり。

use super::filter_image::{check, doc64, draw};
use super::*;
use crate::filter::{FLAT_ALL, K_LIGHT, K_RASTER, NO_SLOT, PlanPrim};
use crate::raster::PixelBox;

mod data;

/// Chrome の行と照らすデータの 1 組：名前・中身・svg の属性・6 行・許す成分の差。
type Case = (&'static str, &'static str, &'static str, &'static str, u8);

/// データの中身の置き換えの印（`{m}`：面の絵・`{n}` と `{b}`：画像）を戻す。
fn expand(inner: &str) -> String {
    inner.replace("{m}", data::SURFACE).replace("{n}", data::NOISE).replace("{b}", data::BLACK)
}

/// 行の画素の並びの、まとめた画素（「数*画素」）を戻す。
fn unroll(rows: &str) -> String {
    let one = |t: &str| t.split_once('*').map_or_else(|| t.to_owned(), |(n, v)| v.repeat(n.parse().unwrap()));
    rows.split(' ').map(one).collect()
}

/// データの組を Chrome の行と照らし（置き換えの印とまとめた画素を戻してから）、許す差を超えたものを返す。
fn check_all(cases: &[Case]) -> Vec<String> {
    let text: Vec<(String, String)> = cases.iter().map(|c| (expand(c.1), unroll(c.3))).collect();
    let full: Vec<(&str, &str, &str, &str, u8)> =
        cases.iter().zip(&text).map(|(c, (s, rows))| (c.0, s.as_str(), c.2, rows.as_str(), c.4)).collect();
    check(&full)
}

/// 組の名前・組・許す差の最大。
const GROUPS: [(&str, &[Case], u8); 15] = [
    ("value", data::VALUE, 1),
    ("edge", data::EDGE, 1),
    ("syntax", data::SYNTAX, 1),
    ("space", data::SPACE, 1),
    ("chain", data::CHAIN, 1),
    ("units", data::UNITS, 2),
    ("local", data::LOCAL, 1),
    ("flat", data::FLAT, 1),
    ("special", data::SPECIAL, 1),
    ("content", data::CONTENT, 2),
    ("boxes", data::BOXES, 0),
    ("narrow", data::NARROW, 1),
    ("reach", data::REACH, 1),
    ("image", data::IMAGE, 6),
    ("known", data::KNOWN, 255),
];

/// 照明は Chrome と同じ（ADR-215）：値（`VALUE`）・法線の枠（`EDGE`）・文法と光源の選び方（`SYNTAX`）・変形と単位（`UNITS`）・
/// 決まった色の α（`FLAT`）・光源が面に触れる形とあふれる大きさ（`SPECIAL`）・linearRGB（`SPACE`）・連鎖（`CHAIN`）は ±1
/// （指数の大きい冪とちょうど半分の丸め。縮小の下は ±2）の内。回した・斜めの群の下（`LOCAL`）も ±1。
/// 中身の箱（`CONTENT`）とその積み方（`BOXES`：f32 の丸めの分だけ画素の境から出る辺）・後ろの段が要る範囲を狭める形（`NARROW`）・段ごとの値の箱（`REACH`）は、どの辺で縁の画素を
/// くり返すかまで同じ。feImage（`IMAGE`）は写しの丸めの差だけ。既知の差は `KNOWN`（ADR-215 (8)）。
#[test]
fn lighting_matches_chrome() {
    for (name, cases, most) in GROUPS {
        let bad = check_all(cases);
        assert!(bad.is_empty(), "{name}：Chrome と違う：\n{}", bad.join("\n"));
        for c in cases {
            assert!(c.4 <= most, "{name} {}：許す差 {}", c.0, c.4);
        }
    }
}

const BIG: &str = "filterUnits=\"userSpaceOnUse\" x=\"-60\" y=\"-60\" width=\"240\" height=\"200\"";
const SRGB: &str = "color-interpolation-filters=\"sRGB\"";
const FAR: &str = "<feDistantLight azimuth=\"30\" elevation=\"45\"/>";

fn diffuse(attrs: &str, light: &str) -> String {
    format!("<feDiffuseLighting {attrs}>{light}</feDiffuseLighting>")
}

fn specular(attrs: &str, light: &str) -> String {
    format!("<feSpecularLighting {attrs}>{light}</feSpecularLighting>")
}

/// 種つきの小さな乱数。
struct Rng(u64);

impl Rng {
    fn i(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }

    /// `lo` 以上 `hi` 未満の 1/8 刻みの数（文字と f32 と f64 で同じ値）。
    fn f(&mut self, lo: i64, hi: i64) -> f64 {
        lo as f64 + self.i(((hi - lo) * 8) as u64) as f64 / 8.0
    }
}

/// 素朴な照明の光源。
enum Naive {
    Distant([f64; 2]),
    Point([f64; 3]),
    /// 位置・pointsAt・指数・円錐の角
    Spot([f64; 3], [f64; 3], f64, f64),
}

fn normal(v: [f64; 3]) -> [f64; 3] {
    let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if n == 0.0 { v } else { v.map(|c| c / n) }
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// 素朴な f64 の照明の 1 画素（仕様の式に、Chrome の Sobel の係数 1/4 と円錐の縁の幅を入れたもの）。`alpha` は画素の α（0〜1）。
fn naive(
    alpha: &dyn Fn(i64, i64) -> f64,
    (x, y): (i64, i64),
    (ss, k, exp): (f64, f64, Option<f64>),
    col: [f64; 3],
    light: &Naive,
) -> [f64; 4] {
    let mut g = [0.0f64; 2];
    for (d, w) in [(-1i64, 1.0), (0, 2.0), (1, 1.0)] {
        g[0] += w * (alpha(x + 1, y + d) - alpha(x - 1, y + d)) / 4.0;
        g[1] += w * (alpha(x + d, y + 1) - alpha(x + d, y - 1)) / 4.0;
    }
    let n = normal([-ss * g[0], -ss * g[1], 1.0]);
    let at = [x as f64 + 0.5, y as f64 + 0.5, ss * alpha(x, y)];
    let to = |p: &[f64; 3]| normal([p[0] - at[0], p[1] - at[1], p[2] - at[2]]);
    let (l, fall) = match light {
        Naive::Distant([a, e]) => {
            let (a, e) = (a.to_radians(), e.to_radians());
            ([a.cos() * e.cos(), a.sin() * e.cos(), e.sin()], 1.0)
        }
        Naive::Point(p) => (to(p), 1.0),
        Naive::Spot(p, q, e, cone) => {
            let l = to(p);
            let s = normal([q[0] - p[0], q[1] - p[1], q[2] - p[2]]);
            let c = -dot(l, s);
            let edge = ((c - cone.to_radians().cos()) / 0.016).clamp(0.0, 1.0);
            (l, if c <= 0.0 { 0.0 } else { c.powf(*e) * edge })
        }
    };
    let v = match exp {
        None => k * dot(n, l) * fall,
        Some(e) => k * dot(n, normal([l[0], l[1], l[2] + 1.0])).max(0.0).powf(e) * fall,
    };
    let c = col.map(|c| (c / 255.0 * v).clamp(0.0, 1.0) * 255.0);
    [c[0], c[1], c[2], if exp.is_some() { c[0].max(c[1]).max(c[2]) } else { 255.0 }]
}

/// 素朴な f64 の式と ±1 の内で同じ（乱数の面・定数・光源。違う成分はわずか：丸めの境だけ）。
#[test]
fn lighting_matches_the_naive_formula() {
    let mut r = Rng(0x0e2d_0000_1717_0001);
    let (mut parts, mut off) = (0usize, 0usize);
    for case in 0..60 {
        // 面：4 × 4 の升の α（51 の倍数）。升はキャンバスの外へもはみ出す
        let cells: Vec<u64> = (0..18 * 12).map(|_| r.i(6)).collect();
        let alpha = |x: i64, y: i64| cells[(((y + 4) / 4) * 18 + (x + 4) / 4) as usize] as f64 * 51.0 / 255.0;
        let body: String = (0..12i64)
            .flat_map(|j| (0..18i64).map(move |i| (i, j)))
            .map(|(i, j)| {
                let a = cells[(j * 18 + i) as usize];
                format!(
                    "<rect x=\"{}\" y=\"{}\" width=\"4\" height=\"4\" fill-opacity=\".{}\"/>",
                    i * 4 - 4,
                    j * 4 - 4,
                    a * 2
                )
                .replace("\".10\"", "\"1\"")
            })
            .collect();
        let (ss, k) = (r.f(-6, 7), r.f(0, 3));
        let exp = (r.i(2) == 0).then(|| r.f(1, 30));
        let col = [r.i(256), r.i(256), r.i(256)];
        let mut p = || [r.f(-10, 74), r.f(-10, 50), r.f(7, 60)];
        let (a, b) = (p(), p());
        let (light, tag) = match r.i(3) {
            0 => {
                let v = [r.f(-200, 200), r.f(5, 85)];
                (Naive::Distant(v), format!("<feDistantLight azimuth=\"{}\" elevation=\"{}\"/>", v[0], v[1]))
            }
            1 => (Naive::Point(a), format!("<fePointLight x=\"{}\" y=\"{}\" z=\"{}\"/>", a[0], a[1], a[2])),
            _ => {
                let (e, cone) = (r.f(1, 12), r.f(8, 80));
                let b = [b[0], b[1], b[2] - 60.0];
                let tag = format!(
                    "<feSpotLight x=\"{}\" y=\"{}\" z=\"{}\" pointsAtX=\"{}\" pointsAtY=\"{}\" pointsAtZ=\"{}\" \
                     specularExponent=\"{e}\" limitingConeAngle=\"{cone}\"/>",
                    a[0], a[1], a[2], b[0], b[1], b[2]
                );
                (Naive::Spot(a, b, e, cone), tag)
            }
        };
        let attrs = format!("surfaceScale=\"{ss}\" lighting-color=\"rgb({},{},{})\"", col[0], col[1], col[2]);
        let prim = match exp {
            None => diffuse(&format!("{attrs} diffuseConstant=\"{k}\""), &tag),
            Some(e) => specular(&format!("{attrs} specularConstant=\"{k}\" specularExponent=\"{e}\""), &tag),
        };
        let src = doc64("", &format!("<filter id=\"f\" {BIG} {SRGB}>{prim}</filter><g filter=\"url(#f)\">{body}</g>"));
        let (px, w, h) = draw(&src);
        for y in 0..i64::from(h) {
            for x in 0..i64::from(w) {
                let mut want = naive(&alpha, (x, y), (ss, k, exp), col.map(|c| c as f64), &light);
                if exp.is_some() && k <= 0.0 {
                    want = [0.0, 0.0, 0.0, 255.0];
                }
                let i = ((y * i64::from(w) + x) * 4) as usize;
                for (g, v) in px[i..i + 4].iter().zip(want) {
                    let d = (f64::from(*g) - v).abs();
                    assert!(d < 1.01, "{case} 件目 ({x}, {y})：{:?} と {want:?}\n{src}", &px[i..i + 4]);
                    parts += 1;
                    off += usize::from(d > 0.51);
                }
            }
        }
    }
    assert!(off * 200 < parts, "丸めの違い {off} / {parts}");
}

/// 文書のただ 1 つの照明の計画のプリミティブ。
fn light_of(src: &str) -> PlanPrim {
    let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
    let t = d.build(&crate::fuzzing::fuzz_resources(), &Never).unwrap();
    let plan = t.plan(&RenderOptions::DEFAULT, &Never).unwrap();
    let c: Vec<_> = plan.fprims.as_slice().iter().filter(|p| p.kind == K_LIGHT).collect();
    assert_eq!(c.len(), 1, "{src}");
    *c[0]
}

/// 部分領域の属性。
fn sub(b: [i64; 4]) -> String {
    format!("x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\"", b[0], b[1], b[2] - b[0], b[3] - b[1])
}

/// 法線の枠（ADR-215 (3)）：自分の部分領域を基本に、出る箱の辺が入りの部分領域の内か同じ所にある側だけ、入りの部分領域の辺まで。
/// 辺ごとに独立（4 辺 × 3 通りの 81 形。Chrome 159 でどれも照らした規則）。
#[test]
fn the_normal_frame_is_decided_per_side() {
    let own = [4i64, 3, 60, 37];
    let input = [16i64, 10, 48, 30];
    for n in 0..81u32 {
        let pick = |k: u32| i64::from(n / 3u32.pow(k) % 3);
        // 出る箱の辺：入りの内（2 画素）・同じ・外（3 画素）
        let step = |k: u32| [2, 0, -3][pick(k) as usize];
        let out = [input[0] + step(0), input[1] + step(1), input[2] - step(2), input[3] - step(3)];
        let src = doc64(
            "",
            &format!(
                "<filter id=\"f\" {BIG} {SRGB}><feOffset in=\"SourceAlpha\" {}/>{}<feOffset {}/></filter>\
                 <rect width=\"64\" height=\"40\" filter=\"url(#f)\"/>",
                sub(input),
                diffuse(&sub(own), FAR),
                sub(out)
            ),
        );
        let p = light_of(&src);
        let side = |k: usize| if pick(k as u32) == 2 { own[k] } else { input[k] };
        assert_eq!(p.zone, PixelBox { x0: out[0], y0: out[1], x1: out[2], y1: out[3] }, "{n}");
        assert_eq!(p.tile, PixelBox { x0: side(0), y0: side(1), x1: side(2), y1: side(3) }, "{n}：{src}");
    }
    // 部分領域のない中身を直に読む照明の枠は、自分の部分領域
    let src = doc64(
        "",
        &format!(
            "<filter id=\"f\" {BIG} {SRGB}>{}</filter><rect x=\"9\" y=\"9\" width=\"20\" height=\"9\" filter=\"url(#f)\"/>",
            diffuse(&sub(own), FAR)
        ),
    );
    assert_eq!(light_of(&src).tile, PixelBox { x0: 4, y0: 3, x1: 60, y1: 37 });
}

/// 法線の枠の決め（`light::frames`）は、払いが見積もりの式の内で、渡した要る範囲と借りた欄を元に戻す：変えるのは照明の枠と、縮めた
/// feImage の写し方だけ（`crop` は区画の決めがこのあと書く）。照明のない filter では何も払わず、何も変えない。
#[test]
fn deciding_the_frames_restores_what_it_borrows() {
    let area = PixelBox { x0: 0, y0: 0, x1: 64, y1: 40 };
    let cases = [data::REACH, data::NARROW, data::CONTENT, data::CHAIN, data::IMAGE].concat();
    let plain =
        ("plain", "<filter id=\"f\"><feTile in=\"SourceAlpha\"/></filter><rect filter=\"url(#f)\"/>", "", "", 0);
    let (mut lit, mut most) = (0, 0u64);
    for c in cases.iter().chain([&plain]) {
        let src = doc64(c.2, &expand(c.1));
        let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
        let t = d.build(&crate::fuzzing::fuzz_resources(), &Never).unwrap();
        for (i, u) in t.fuses.as_slice().iter().enumerate() {
            if u.segs == 0 {
                continue;
            }
            let b = Budget::new(Stage::Plan, u64::MAX, u64::MAX, &Never);
            let (mut prims, mut inputs) = (MVec::new(&b), MVec::new(&b));
            let m = Transform::IDENTITY;
            crate::filter::geometry(&t, i as u32, &m, [1.0, 1.0], &mut prims, &mut inputs, &b).unwrap();
            let mut needs = vec![PixelBox::EMPTY; prims.len()];
            crate::filter::plan_back(prims.as_mut_slice(), inputs.as_slice(), area, area, &mut needs, &b).unwrap();
            let (before, kept) = (prims.as_slice().to_vec(), needs.clone());
            let from = b.work();
            let ps = prims.as_mut_slice();
            crate::filter::light::frames((&t, i as u32, &m), ps, inputs.as_slice(), area, &mut needs, &b).unwrap();
            let paid = b.work() - from;
            let bound = crate::filter::light::frames_work(ps, inputs.len() as u64);
            assert!(paid <= bound, "{}：払い {paid} > 式 {bound}", c.0);
            assert_eq!(needs, kept, "{}", c.0);
            if !ps.iter().any(|p| p.kind == K_LIGHT) {
                assert_eq!((paid, bound), (0, 0), "{}", c.0);
                assert_eq!(ps, before, "{}", c.0);
                continue;
            }
            lit += 1;
            most = most.max(paid * 100 / bound);
            for (p, q) in ps.iter().zip(&before) {
                // `zone` は幾何の段の層の箱（[`crate::filter::disp::layer`]）で、このあとはどの段も読まない
                let mut p = PlanPrim { crop: q.crop, zone: q.zone, ..*p };
                match p.kind {
                    K_LIGHT => p.tile = q.tile,
                    K_RASTER => p.sample = q.sample,
                    _ => {}
                }
                assert_eq!(p, *q, "{}", c.0);
            }
        }
    }
    // 式はゆるすぎない（2 度目の決めのある層は、式の値にちょうど届く）
    assert!(lit > 150 && most == 100, "{lit} {most}");
}

/// 縮めた feImage の写し方は読み手で決まる（ADR-215 (3)）：2 つの入りの合成と、sRGB の照明・核 1 つの feConvolveMatrix だけが読む
/// 画像は段（mipmap）を使わず（3）、ほかも読む画像は段を使う（0）。照明のない filter と、縮めない画像は変えない。
#[test]
fn shrunken_images_are_sampled_by_their_readers() {
    const L: &str = "<feDistantLight elevation=\"40\"/>";
    const LIN: &str = "color-interpolation-filters=\"linearRGB\"";
    let lit =
        |i: &str, attrs: &str| format!("<feDiffuseLighting in=\"{i}\" result=\"l\" {attrs}>{L}</feDiffuseLighting>");
    let mix = |a: &str, b: &str, op: &str| format!("<feComposite in=\"{a}\" in2=\"{b}\" {op}/>");
    let (srgb, lin) = (lit("t", ""), lit("t", LIN));
    let own = lit("SourceAlpha", "");
    // 前の段の結果を照らす
    let after = |pre: String| format!("{pre}<feDiffuseLighting result=\"l\">{L}</feDiffuseLighting>");
    let conv =
        |n: u32, k: &str, a: &str| format!("<feConvolveMatrix in=\"t\" order=\"{n}\" kernelMatrix=\"{k}\" {a}/>");
    let nine = "0 1 0 1 1 1 0 1 0";
    let cases: Vec<(String, u8)> = vec![
        (srgb.clone(), 3),
        (lin.clone(), 0),
        (format!("<feOffset in=\"t\" dx=\"3\" result=\"o\"/>{}", lit("o", "")), 3),
        (format!("<feOffset in=\"t\" dx=\".5\" result=\"o\"/>{}", lit("o", "")), 0),
        (format!("<feMerge><feMergeNode in=\"t\"/></feMerge>{}", lit("", "")), 3),
        (format!("<feMerge><feMergeNode in=\"t\"/><feMergeNode/></feMerge>{}", lit("", "")), 0),
        (format!("<feColorMatrix in=\"t\" type=\"saturate\" values=\".5\" result=\"o\"/>{}", lit("o", "")), 0),
        // 合成：照明も直に読む画像は合わせ、照明に届かない画像は変えない
        (format!("{srgb}{}", mix("l", "t", "operator=\"in\"")), 3),
        (format!("{own}{}", mix("l", "t", "operator=\"in\"")), 0),
        (format!("{lin}{}", mix("l", "t", "operator=\"in\"")), 0),
        (format!("{own}<feBlend in=\"t\" in2=\"l\" mode=\"multiply\"/>"), 0),
        // 合成を通して照明に届く
        (after(mix("t", "SourceAlpha", "operator=\"in\"")), 3),
        (after(mix("SourceAlpha", "t", "operator=\"out\"")), 3),
        (after("<feBlend in=\"t\" in2=\"SourceAlpha\" mode=\"multiply\"/>".into()), 3),
        (format!("{}{}", mix("t", "SourceAlpha", "operator=\"in\" result=\"m\""), lit("m", LIN)), 3),
        (after(format!("{}<feGaussianBlur stdDeviation=\"1\"/>", mix("t", "SourceAlpha", "operator=\"in\""))), 3),
        (format!("{}{own}{}", mix("t", "SourceAlpha", "result=\"m\""), mix("l", "m", "operator=\"in\"")), 0),
        (
            after(format!(
                "<feColorMatrix in=\"t\" type=\"saturate\" values=\".5\" result=\"o\"/>{}",
                mix("SourceAlpha", "o", "")
            )),
            3,
        ),
        // 照明に届く枝と届かない枝：段を使わずに読むものだけなら合わせる
        (format!("{}{}", after(mix("t", "SourceAlpha", "operator=\"in\"")), mix("l", "t", "operator=\"in\"")), 3),
        (format!("{}<feTile in=\"t\"/>", after(mix("t", "SourceAlpha", "operator=\"in\""))), 0),
        // 片方の入りをそのまま出す arithmetic は、読み手の読み手で決まる
        (after(mix("t", "SourceAlpha", "operator=\"arithmetic\" k2=\"1\"")), 3),
        (after(format!("{}<feTile/>", mix("t", "SourceAlpha", "operator=\"arithmetic\" k2=\"1\""))), 0),
        (after(format!("{}<feTile/>", mix("SourceAlpha", "t", "operator=\"arithmetic\" k3=\"1\""))), 0),
        (after(format!("{}<feTile/>", mix("t", "SourceAlpha", "operator=\"arithmetic\" k2=\"1\" k3=\"1\""))), 3),
        // 核の大きさと色の空間
        (after(conv(1, "1", "")), 3),
        (after(conv(3, nine, "")), 0),
        (after(conv(1, "1", LIN)), 0),
        // 段を使って読むものも読む・画像が出力
        (format!("{srgb}<feMerge><feMergeNode in=\"t\"/><feMergeNode in=\"l\"/></feMerge>"), 0),
        (format!("{srgb}<feTile in=\"t\"/>"), 0),
        (format!("{srgb}<feMerge><feMergeNode in=\"t\"/></feMerge>"), 0),
        (format!("{own}{}", mix("SourceAlpha", "SourceGraphic", "")), 0),
        // 照明のない filter
        (mix("t", "SourceAlpha", "operator=\"in\""), 0),
    ];
    let sample = |body: &str, side: u32| {
        let src = doc64(
            "",
            &format!(
                "<filter id=\"f\" {BIG} {SRGB}><feImage href=\"{}\" width=\"{side}\" height=\"{side}\" result=\"t\"/>{body}</filter>\
                 <rect width=\"64\" height=\"40\" filter=\"url(#f)\"/>",
                data::NOISE
            ),
        );
        let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
        let t = d.build(&crate::fuzzing::fuzz_resources(), &Never).unwrap();
        let plan = t.plan(&RenderOptions::DEFAULT, &Never).unwrap();
        plan.fprims.as_slice().iter().find(|p| p.kind == K_RASTER).unwrap().sample
    };
    for (body, want) in &cases {
        assert_eq!(sample(body, 9), *want, "{body}");
    }
    // 拡大（三次）は変えない
    assert_eq!(sample(&srgb, 60), 1);
}

/// 決まった色（feFlood）を読む照明の決め（ADR-215 (6)）：区域の画素とその隣（枠の内）がどれも決まった色の箱に収まれば、入りを
/// 写さずに α を 1 つの値で読む（ずらし・入り 1 つの feMerge・折り返さないか隙間なく敷くタイル越しも）。はみ出す形は 8 ビットの
/// 中の区画から。
#[test]
fn flat_heights_are_read_once_when_the_taps_stay_inside() {
    const LIN: &str = "";
    let cases: &[(&str, &str, &str, &str, bool)] = &[
        // 色の空間・feFlood の部分領域・間のプリミティブ・照明の部分領域・1 つの値で読むか
        (SRGB, "", "", "", true),
        (LIN, "", "", "", true),
        (SRGB, "x=\"0\" y=\"0\" width=\"64\" height=\"40\"", "", "", true),
        (SRGB, "x=\"0\" y=\"0\" width=\"64\" height=\"40\"", "", "x=\"-1\" y=\"0\" width=\"65\" height=\"40\"", true),
        // 部分領域を書かない照明は、入りの部分領域を継ぐ
        (SRGB, "x=\"1\" y=\"0\" width=\"63\" height=\"40\"", "", "", true),
        (SRGB, "x=\"1\" y=\"0\" width=\"63\" height=\"40\"", "", "x=\"0\" y=\"0\" width=\"64\" height=\"40\"", false),
        (SRGB, "x=\"8\" y=\"6\" width=\"48\" height=\"28\"", "", "x=\"9\" y=\"7\" width=\"46\" height=\"26\"", true),
        (SRGB, "x=\"8\" y=\"6\" width=\"48\" height=\"28\"", "", "x=\"7\" y=\"7\" width=\"46\" height=\"26\"", false),
        (SRGB, "", "<feOffset dx=\"3\" dy=\"-2\"/>", "", true),
        (SRGB, "", "<feMerge><feMergeNode/></feMerge>", "", true),
        (SRGB, "", "<feGaussianBlur stdDeviation=\"2\"/>", "", false),
        (SRGB, "", "<feOffset x=\"8\" y=\"8\" width=\"9\" height=\"9\"/><feTile/>", "", true),
        (
            SRGB,
            "x=\"8\" y=\"8\" width=\"5\" height=\"9\"",
            "<feOffset x=\"8\" y=\"8\" width=\"9\" height=\"9\"/><feTile/>",
            "",
            false,
        ),
    ];
    for (n, (space, flood, mid, own, want)) in cases.iter().enumerate() {
        let src = doc64(
            "",
            &format!(
                "<filter id=\"f\" {BIG} {space}><feFlood flood-opacity=\".3\" {flood}/>{mid}{}</filter>\
                 <rect width=\"64\" height=\"40\" filter=\"url(#f)\"/>",
                diffuse(own, FAR)
            ),
        );
        let p = light_of(&src);
        assert_eq!(p.flat, if *want { FLAT_ALL } else { 0 }, "{n}：{src}");
        assert_eq!(p.mid_slot == NO_SLOT, *want, "{n}：中の区画");
    }
    // 1 つの値で読んでも、写して読んでも、平らな面の遠い光の絵は同じ
    let pic = |mid: &str| {
        draw(&doc64(
            "",
            &format!(
                "<filter id=\"f\" {BIG} {SRGB}><feFlood flood-opacity=\".3\"/>{mid}{}</filter>\
                 <rect width=\"64\" height=\"40\" filter=\"url(#f)\"/>",
                diffuse("surfaceScale=\"9\"", FAR)
            ),
        ))
        .0
    };
    assert!(pic("") == pic("<feGaussianBlur stdDeviation=\"2\"/>"));
}

/// 光源のない照明・表を作れない値（スポットの pointsAt − 位置が f32 をあふれる）・空の部分領域は透明。拡散は入りの外も部分領域の
/// 全体を不透明に塗る。正でない specularConstant は不透明な黒（ADR-215 (4)(7)）。
#[test]
fn missing_lights_draw_nothing_and_lights_fill_the_subregion() {
    let pic = |prim: &str| {
        draw(&doc64(
            "",
            &format!(
                "<filter id=\"f\" {BIG} {SRGB}>{prim}</filter><rect x=\"20\" y=\"10\" width=\"9\" height=\"9\" filter=\"url(#f)\"/>"
            ),
        ))
        .0
    };
    let clear = |prim: &str| assert!(pic(prim).iter().all(|&b| b == 0), "{prim}");
    let over = "<feSpotLight x=\"3e38\" pointsAtX=\"-3e38\"/>";
    let nested = format!("<g>{FAR}</g>");
    for light in ["", "<title>a</title>", "<feFuncA/>", "<fePointLight xmlns=\"\"/>", over, nested.as_str()] {
        clear(&diffuse("", light));
        clear(&specular("", light));
    }
    clear(&diffuse("x=\"500\"", FAR));
    clear(&specular("lighting-color=\"#000\"", FAR));
    let own = "x=\"8\" y=\"6\" width=\"40\" height=\"25\"";
    for prim in [diffuse(own, FAR), specular(&format!("{own} specularConstant=\"-1\""), FAR)] {
        let px = pic(&prim);
        for (i, p) in px.chunks(4).enumerate() {
            let (x, y) = (i % 64, i / 64);
            let inside = (8..48).contains(&x) && (6..31).contains(&y);
            assert_eq!(p[3], if inside { 255 } else { 0 }, "{prim} ({x}, {y})");
        }
    }
    assert!(pic(&specular("specularConstant=\"0\"", FAR)).chunks(4).all(|p| p == [0, 0, 0, 255]));
}

/// 極端な値（f32 の端・非正規数・角の大きな値）でも、読む・作る・描くを通る（panic しない・断らない）。
#[test]
fn extreme_values_draw_without_failing() {
    const V: [&str; 9] = ["0", "-0.0", "3.4e38", "-3.4e38", "1e-45", "1e19", "-1e30", "0.5", "1e39"];
    let mut r = Rng(0x0e2d_0000_5a5a_0003);
    for _ in 0..300 {
        let mut v = || V[r.i(9) as usize];
        let attrs = format!(
            "surfaceScale=\"{}\" diffuseConstant=\"{}\" specularConstant=\"{}\" specularExponent=\"{}\"",
            v(),
            v(),
            v(),
            v()
        );
        let lights = [
            format!("<feDistantLight azimuth=\"{}\" elevation=\"{}\"/>", v(), v()),
            format!("<fePointLight x=\"{}\" y=\"{}\" z=\"{}\"/>", v(), v(), v()),
            format!(
                "<feSpotLight x=\"{}\" y=\"{}\" z=\"{}\" pointsAtX=\"{}\" pointsAtY=\"{}\" pointsAtZ=\"{}\" \
                 specularExponent=\"{}\" limitingConeAngle=\"{}\"/>",
                v(),
                v(),
                v(),
                v(),
                v(),
                v(),
                v(),
                v()
            ),
        ];
        let units = ["", "primitiveUnits=\"objectBoundingBox\""][r.i(2) as usize];
        let t = ["", "scale(1e-3 1e3)", "scale(1e6)", "rotate(30)", "scale(-1 1)"][r.i(5) as usize];
        for light in &lights {
            for prim in [diffuse(&attrs, light), specular(&attrs, light)] {
                let src = doc64(
                    "",
                    &format!(
                        "<filter id=\"f\" {units}>{prim}</filter><g transform=\"{t}\">\
                         <rect x=\"1\" y=\"1\" width=\"30\" height=\"20\" fill-opacity=\".5\" filter=\"url(#f)\"/></g>"
                    ),
                );
                let (px, ..) = draw(&src);
                // 乗算済み：色は α を超えない
                assert!(px.chunks(4).all(|p| p[..3].iter().all(|c| *c <= p[3])), "{src}");
            }
        }
    }
}

/// 確かめに通す文書：データの組のすべて（64 × 40）。
fn data_docs() -> Vec<String> {
    GROUPS.iter().flat_map(|g| g.1.iter()).map(|c| doc64(c.2, &expand(c.1))).collect()
}

/// 120 × 80 の中身（グラデーション・半透明の円・線）の群（変形 `t`）。
fn doc(t: &str, attr: &str) -> String {
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"120\" height=\"80\"><defs>\
         <linearGradient id=\"gr\" x1=\"0\" y1=\"0\" x2=\"1\" y2=\"1\"><stop offset=\"0\" stop-color=\"#f40\" stop-opacity=\".9\"/>\
         <stop offset=\".5\" stop-color=\"#2c4\" stop-opacity=\".5\"/><stop offset=\"1\" stop-color=\"#14f\"/></linearGradient>\
         {}</defs><g transform=\"{t}\"><g {attr}><rect x=\"30\" y=\"18\" width=\"50\" height=\"36\" fill=\"url(#gr)\"/>\
         <circle cx=\"80\" cy=\"52\" r=\"13\" fill=\"#fc0\" fill-opacity=\".7\"/>\
         <path d=\"M24 60 L52 66 L70 58\" fill=\"none\" stroke=\"#036\" stroke-width=\"3\"/></g></g></svg>",
        defs()
    )
}

/// 格子・回転・斜めの群の変形。
const FRAMES: [&str; 3] = ["", "rotate(23 60 40)", "matrix(1.3 .2 -.4 .9 10 5)"];

const IDS: [&str; 12] = ["a", "b", "c", "d", "e", "h", "i", "k", "l", "n", "o", "z"];

/// 確かめに使う filter の要素の並び（id は [`IDS`]）。
fn defs() -> String {
    let point = "<fePointLight x=\"40\" y=\"20\" z=\"25\"/>";
    let spot = "<feSpotLight x=\"20\" y=\"10\" z=\"40\" pointsAtX=\"60\" pointsAtY=\"45\" specularExponent=\"4\" limitingConeAngle=\"30\"/>";
    let blur = "<feGaussianBlur in=\"SourceAlpha\" stdDeviation=\"1.5\" result=\"b\"/>";
    let big = |id: &str, space: &str, body: &str| format!("<filter id=\"{id}\" {BIG} {space}>{body}</filter>");
    [
        big("a", SRGB, &diffuse("surfaceScale=\"4\"", FAR)),
        big("b", "", &specular("surfaceScale=\"3\" specularExponent=\"9\" lighting-color=\"#fc8\"", point)),
        big("c", "", &diffuse("surfaceScale=\"-5\" x=\"33.5\" y=\"20.4\" width=\"40.2\" height=\"30.7\"", spot)),
        // 浮き彫り：ぼかした α を照らし、元に重ねる
        big(
            "d",
            SRGB,
            &format!(
                "{blur}{}<feComposite in2=\"SourceAlpha\" operator=\"in\" result=\"l\"/>\
                 <feMerge><feMergeNode in=\"SourceGraphic\"/><feMergeNode in=\"l\"/></feMerge>",
                specular("in=\"b\" surfaceScale=\"5\" specularExponent=\"16\"", point)
            ),
        ),
        // 既定の領域と objectBoundingBox の単位
        format!("<filter id=\"e\">{}</filter>", diffuse("", spot)),
        format!(
            "<filter id=\"h\" primitiveUnits=\"objectBoundingBox\">{}</filter>",
            diffuse("x=\".1\" y=\".1\" width=\".7\" height=\".8\"", "<fePointLight x=\".2\" y=\".3\" z=\".4\"/>")
        ),
        // 切った入り・ずらし・タイルとの前後
        big(
            "i",
            SRGB,
            &format!(
                "<feOffset in=\"SourceAlpha\" x=\"30\" y=\"20\" width=\"40\" height=\"30\"/>{}<feOffset dx=\"3.4\" dy=\"-2.6\"/>",
                diffuse("surfaceScale=\"3\"", FAR)
            ),
        ),
        big("k", "", &format!("{}{}", specular("surfaceScale=\"6\"", FAR), diffuse("surfaceScale=\"3\"", point))),
        big("l", SRGB, &format!("<feFlood flood-opacity=\".3\" x=\"30\" y=\"20\" width=\"50\" height=\"30\"/>{}", diffuse("", point))),
        big("n", SRGB, &format!("<feFlood flood-opacity=\".3\"/>{}", diffuse("surfaceScale=\"9\"", spot))),
        big(
            "o",
            "",
            &format!(
                "{}<feTile/><feGaussianBlur stdDeviation=\"1 0\"/>",
                diffuse("x=\"40\" y=\"24\" width=\"17\" height=\"13\"", point)
            ),
        ),
        // 光源がない（透明）・表を作れない照明のあとの連鎖
        big(
            "z",
            SRGB,
            &format!(
                "{}<feMerge><feMergeNode/><feMergeNode in=\"SourceGraphic\"/></feMerge>{}",
                diffuse("", ""),
                specular("result=\"q\"", "<feSpotLight x=\"3e38\" pointsAtX=\"-3e38\"/>")
            ),
        ),
    ]
    .concat()
}

fn framed(t: &str) -> Vec<String> {
    IDS.iter().map(|id| doc(t, &format!("filter=\"url(#{id})\""))).collect()
}

/// filter の並び・拡大と反転・入れ子・pattern と marker と mask の中身。
fn mixed() -> Vec<String> {
    vec![
        doc("", "style=\"filter: url(#a) url(#d) blur(1px) url(#c)\""),
        doc("rotate(-9 60 40)", "style=\"filter: invert(.3) url(#d) url(#d) url(#i) opacity(.7)\""),
        doc("translate(-30 -20) scale(1.7)", "filter=\"url(#c)\""),
        doc("scale(.37)", "filter=\"url(#b)\""),
        doc("matrix(-1 0 0 1 120 0)", "filter=\"url(#i)\""),
        doc("scale(3 .5)", "filter=\"url(#d)\""),
        doc("", "filter=\"url(#k)\"").replace("<circle", "<circle filter=\"url(#d) url(#a)\""),
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"120\" height=\"80\"><defs>{}\
             <pattern id=\"pt\" x=\"3\" y=\"5\" width=\"40\" height=\"30\" patternUnits=\"userSpaceOnUse\"><rect x=\"8\" y=\"8\" width=\"20\" height=\"12\" fill=\"#fc0\" filter=\"url(#e)\"/></pattern>\
             <marker id=\"mk\" markerWidth=\"30\" markerHeight=\"30\" refX=\"15\" refY=\"15\" markerUnits=\"userSpaceOnUse\" orient=\"auto\"><circle cx=\"15\" cy=\"15\" r=\"7\" fill=\"#fc0\" filter=\"url(#d)\"/></marker>\
             <clipPath id=\"ck\"><circle cx=\"60\" cy=\"40\" r=\"36\"/></clipPath>\
             <mask id=\"m\"><rect x=\"10\" y=\"10\" width=\"90\" height=\"50\" fill=\"#fff\" filter=\"url(#h)\"/></mask></defs>\
             <rect width=\"120\" height=\"50\" fill=\"url(#pt)\"/><path d=\"M10 65 L60 60 L110 70\" fill=\"none\" stroke=\"#333\" marker-mid=\"url(#mk)\" marker-end=\"url(#mk)\"/>\
             <rect x=\"30\" y=\"20\" width=\"50\" height=\"40\" fill=\"#06c\" clip-path=\"url(#ck)\" mask=\"url(#m)\" filter=\"url(#b) url(#d)\"/></svg>",
            defs()
        ),
    ]
}

fn docs() -> Vec<String> {
    let mut v = data_docs();
    for t in FRAMES {
        v.extend(framed(t));
    }
    v.extend(mixed());
    v
}

/// 文書を、描く段までの確かめ（頭の 4 バイト `heads` で倍率と範囲を変える）に通す。
fn pass(docs: &[String], heads: &[[u8; 4]]) {
    for src in docs {
        let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
        d.build(&crate::fuzzing::fuzz_resources(), &Never).unwrap_or_else(|e| panic!("{e:?} {src}"));
        for head in heads {
            let mut data = head.to_vec();
            data.extend_from_slice(src.as_bytes());
            let out = crate::fuzzing::render_ops_limited(
                &data,
                &crate::fuzzing::fuzz_resources(),
                &crate::limits::Limits::DEFAULT,
                &crate::limits::RenderLimits::DEFAULT,
            );
            assert_eq!(out.check, crate::fuzzing::Check::Ok, "{head:?} {src}");
        }
    }
}

const HEADS: [[u8; 4]; 6] =
    [[0, 0, 0, 0], [8, 0, 0, 0], [1, 37, 41, 0x35], [3, 200, 10, 0xf2], [5, 9, 99, 0x77], [15, 3, 2, 0]];

/// 乱数の照明の文書 1 つ：種類・値（ふつうと極端）・領域・部分領域・色の空間・入り・あとの段・変形・単位・外の群の掛け合わせ。
fn random_doc(r: &mut Rng) -> String {
    fn pick<'a>(r: &mut Rng, v: &[&'a str]) -> &'a str {
        v[r.i(v.len() as u64) as usize]
    }
    // 8 つに 1 つは極端な値
    fn num(r: &mut Rng, lo: i64, hi: i64) -> String {
        const EDGE: [&str; 8] = ["0", "3.4e38", "-3.4e38", "1e-45", "1e19", "x", "-1e5", "1e39"];
        if r.i(8) == 0 { pick(r, &EDGE).to_owned() } else { r.f(lo, hi).to_string() }
    }
    let obb = r.i(5) == 0;
    let (lo, hi) = if obb { (-1, 2) } else { (-20, 80) };
    let light = match r.i(4) {
        0 => format!("<feDistantLight azimuth=\"{}\" elevation=\"{}\"/>", num(r, -200, 400), num(r, -30, 120)),
        1 => format!("<fePointLight x=\"{}\" y=\"{}\" z=\"{}\"/>", num(r, lo, hi), num(r, lo, hi), num(r, lo, hi)),
        _ => format!(
            "<feSpotLight x=\"{}\" y=\"{}\" z=\"{}\" pointsAtX=\"{}\" pointsAtY=\"{}\" pointsAtZ=\"{}\" \
             specularExponent=\"{}\" limitingConeAngle=\"{}\"/>",
            num(r, lo, hi),
            num(r, lo, hi),
            num(r, lo, hi),
            num(r, lo, hi),
            num(r, lo, hi),
            num(r, lo, hi),
            num(r, 0, 20),
            num(r, 0, 100)
        ),
    };
    let own = |r: &mut Rng| {
        if obb || r.i(2) == 0 {
            String::new()
        } else {
            let v = [r.f(-15, 40), r.f(-15, 25), r.f(0, 60), r.f(0, 40)];
            format!("x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\"", v[0], v[1], v[2], v[3])
        }
    };
    let pre = match r.i(8) {
        0 => format!("<feFlood flood-opacity=\".3\" {}/>", own(r)),
        1 => format!("<feOffset in=\"SourceAlpha\" dx=\"{}\" {}/>", r.f(-4, 5), own(r)),
        // objectBoundingBox の標準偏差は箱との割合（大きいと、その 1 文書が試験の時間のほとんどを占める）
        2 => {
            let s = if obb { r.f(0, 3) / 16.0 } else { r.f(0, 3) };
            format!("<feGaussianBlur in=\"SourceAlpha\" stdDeviation=\"{s}\"/>")
        }
        3 => format!("<feOffset {}/><feTile {}/>", own(r), own(r)),
        4 => format!("<feFlood flood-opacity=\".7\" {}/><feOffset dx=\"{}\"/>", own(r), r.f(-3, 4)),
        5 => diffuse(&own(r), FAR),
        6 => "<feColorMatrix values=\"1 0 0 0 0 0 1 0 0 0 0 0 1 0 0 0 0 0 -1 1\"/>".to_owned(),
        _ => String::new(),
    };
    let attrs = format!(
        "surfaceScale=\"{}\" diffuseConstant=\"{}\" specularConstant=\"{}\" specularExponent=\"{}\" lighting-color=\"{}\" {}",
        num(r, -9, 10),
        num(r, -1, 4),
        num(r, -1, 4),
        num(r, 0, 40),
        pick(r, &["#fff", "#c86432", "red", "#010203", "#000"]),
        own(r)
    );
    let prim = if r.i(2) == 0 { diffuse(&attrs, &light) } else { specular(&attrs, &light) };
    let post = match r.i(8) {
        0 => format!("<feOffset dx=\"{}\" dy=\"2\" {}/>", r.f(-9, 10), own(r)),
        1 => "<feGaussianBlur stdDeviation=\"1.5 0\"/>".to_owned(),
        2 => "<feComposite in2=\"SourceAlpha\" operator=\"in\"/>".to_owned(),
        3 => format!("<feMerge {}><feMergeNode/><feMergeNode in=\"SourceGraphic\"/></feMerge>", own(r)),
        4 => "<feTile/>".to_owned(),
        5 => "<feMorphology radius=\"2 1\" operator=\"dilate\"/>".to_owned(),
        _ => String::new(),
    };
    let region = match r.i(4) {
        0 => String::new(),
        1 => BIG.to_owned(),
        _ => format!("filterUnits=\"userSpaceOnUse\" {}", own(r)),
    };
    let space = pick(r, &["", SRGB]);
    let units = if obb { "primitiveUnits=\"objectBoundingBox\"" } else { "" };
    let t = pick(
        r,
        &[
            "",
            "",
            "scale(1.5 .75)",
            "translate(64.5 0) scale(-1 1)",
            "rotate(180 32 20)",
            "rotate(25 32 20)",
            "matrix(1 .3 -.4 .8 9 2)",
            "scale(40)",
        ],
    );
    let group = pick(r, &["", "opacity=\".6\"", "filter=\"url(#f)\"", "style=\"filter: blur(1px) url(#f)\""]);
    doc64(
        pick(r, &["", "viewBox=\"3 2 48 30\""]),
        &format!(
            "<filter id=\"f\" {region} {space} {units}>{pre}{prim}{post}</filter><g transform=\"{t}\" {group}><g filter=\"url(#f)\">\
             <rect x=\"9.5\" y=\"6\" width=\"30\" height=\"20\" fill=\"#c86432\" fill-opacity=\".7\"/><circle cx=\"40\" cy=\"22\" r=\"9\"/></g></g>"
        ),
    )
}

/// 乱数の掛け合わせの数（単位 E2d の仕上げでは 2,000 で流した）。
const RANDOM: usize = 60;

/// 同じ確かめ：乱数の掛け合わせ。
#[test]
fn random_documents_pass_the_render_checks() {
    let mut r = Rng(0x0e2d_1234_0000_0007);
    let docs: Vec<String> = (0..RANDOM).map(|_| random_doc(&mut r)).collect();
    pass(&docs, &[HEADS[0], HEADS[2], HEADS[4]]);
}

/// どの文書も木を作れて、描く段までの確かめ（倍率と範囲を変える）を通る（見積もり ≥ 実際と、範囲の描画の一致）：データの組の
/// 前の半分（倍率と範囲は 3 通り）。
#[test]
fn data_documents_pass_the_render_checks() {
    let d = data_docs();
    pass(&d[..d.len() / 2], &[HEADS[0], HEADS[2], HEADS[3]]);
}

/// 同じ確かめ：データの組の後ろの半分。
#[test]
fn later_data_documents_pass_the_render_checks() {
    let d = data_docs();
    pass(&d[d.len() / 2..], &[HEADS[0], HEADS[2], HEADS[3]]);
}

/// 同じ確かめ：格子の群の下の 1 つずつの filter と、filter の並び・拡大と反転・入れ子・pattern と marker と mask の中身。
#[test]
fn grid_documents_pass_the_render_checks() {
    pass(&framed(FRAMES[0]), &HEADS);
    pass(&mixed(), &HEADS);
}

/// 同じ確かめ：回した群の下（局所の面）。
#[test]
fn rotated_documents_pass_the_render_checks() {
    pass(&framed(FRAMES[1]), &HEADS);
}

/// 同じ確かめ：斜めの群の下（局所の面）。
#[test]
fn skewed_documents_pass_the_render_checks() {
    pass(&framed(FRAMES[2]), &HEADS);
}

/// 見積もり（`estimate_with`）と計画。
fn sizes(src: &str) -> (u64, u64, u64) {
    let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
    let t = d.build(&crate::fuzzing::fuzz_resources(), &Never).unwrap();
    let (_, _, tot) = t.estimate_with(&RenderOptions::DEFAULT, Quality::DEFAULT, &Never).unwrap();
    let plan = t.plan(&RenderOptions::DEFAULT, &Never).unwrap();
    (tot.fkernels, plan.fkernels.as_slice().len() as u64, tot.layer_work)
}

/// 文書のただ 1 つの filter の使いの中身の箱（置かなければ None、決められなければ Some(None)）。
fn content_box_of(src: &str) -> Option<Option<[f64; 4]>> {
    let boxes = content_boxes_of(src);
    assert_eq!(boxes.len(), 1, "{src}");
    boxes[0]
}

/// 文書の filter の使いごとの中身の箱。
fn content_boxes_of(src: &str) -> Vec<Option<Option<[f64; 4]>>> {
    let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
    let t = d.build(&crate::fuzzing::fuzz_resources(), &Never).unwrap();
    let of = |vis: u32| {
        let b = t.effects.as_slice().get(vis as usize)?.bbox;
        Some((!b.is_empty()).then_some([b.x0, b.y0, b.x1, b.y1]))
    };
    t.fuses.as_slice().iter().filter(|u| u.segs != 0).map(|u| of(u.vis)).collect()
}

/// 中身の箱（ADR-215 (3)）を置く filter：照明があるもの（中身を直に読まなくても、光源がなくても）。プリミティブでない子は
/// 数えない。
#[test]
fn content_boxes_are_kept_for_filters_with_lights() {
    let at = |body: &str| {
        content_box_of(&doc64(
            "",
            &format!(
                "<filter id=\"f\">{body}</filter><rect x=\"3.5\" y=\"4\" width=\"9\" height=\"5\" filter=\"url(#f)\"/>"
            ),
        ))
    };
    let lit = |attrs: &str| diffuse(attrs, FAR);
    let (own, off) = (Some(Some([3.0, 4.0, 13.0, 9.0])), "<feOffset in=\"SourceAlpha\" result=\"o\"/>");
    for (body, want) in [
        (lit(""), own),
        (specular("in=\"SourceGraphic\"", FAR), own),
        (format!("{off}{}", lit("in=\"o\"")), own),
        (format!("<feFlood/>{}", lit("")), own),
        // 光源のない照明は描かないが、箱は置く（見積もりは同じに数える）
        (diffuse("", ""), own),
        (off.to_owned(), None),
        (format!("{off}<desc>{}</desc><g/>", lit("")), None),
    ] {
        assert_eq!(at(&body), want, "{body}");
    }
}

/// 中身の箱の値と、何も描かない中身（面積 0 の箱）・決められない形（空の箱）。
#[test]
fn content_boxes_follow_the_visible_rects() {
    let defs = format!(
        "<filter id=\"f\">{}</filter><filter id=\"o\"><feOffset/></filter><marker id=\"m\"><path d=\"M0 0H3V3Z\"/></marker>\
         <mask id=\"k\"><rect width=\"9\" height=\"9\" fill=\"#fff\"/></mask>",
        diffuse("", FAR)
    );
    let r = "<rect x=\"3.5\" y=\"4\" width=\"9\" height=\"5\"/>";
    let own = Some([3.0, 4.0, 13.0, 9.0]);
    for (body, want) in [
        (r.to_owned(), own),
        // 数える箱は丸めずに写して filter を掛けた要素の子の座標系で外へ丸め（4,4 と 13,10）、描かれる箱は図形の座標系で外へ丸めて
        // から写す（3.5,4.5 と 13.5,9.5）：その和
        (format!("<g transform=\"translate(.5 .5)\">{r}</g>"), Some([3.5, 4.0, 13.5, 10.0])),
        (
            format!("{r}<rect x=\"20\" y=\"1\" width=\"3\" height=\"2\" visibility=\"hidden\"/>"),
            Some([3.0, 1.0, 23.0, 9.0]),
        ),
        (format!("{r}<rect x=\"20\" y=\"1\" width=\"3\" height=\"0\"/>"), own),
        (format!("{r}<rect x=\"20\" width=\"3\" height=\"2\" display=\"none\"/>"), own),
        // 幅は f32 に丸めてから整数へ外へ
        ("<rect x=\"3\" y=\"4\" width=\"10.0000000001\" height=\"5\"/>".to_owned(), own),
        // f32 を超える値は f32 の端に切る（∞ にしない）。幅 9 は端では足しても変わらないので、右の辺は次の f32（切って f32 の最大）
        (
            format!("{r}<rect x=\"-1e300\" y=\"3\" width=\"9\" height=\"9\" visibility=\"hidden\"/>"),
            Some([f64::from(f32::MIN), 3.0, f64::from(f32::MAX), 12.0]),
        ),
        // パスの数は Chrome の f32 の積み方で読み、相対の点は足すたびに f32 に丸める。左 −25 から右 37 までの幅 62 は f32 で
        // ちょうど表せる
        ("<path d=\"M-25 4H37V9H-25z\"/>".to_owned(), Some([-25.0, 4.0, 37.0, 9.0])),
        // 左 −9.8 から右 12 までの幅は f32 で表せず、次の f32 に上げた 左 ＋ 幅 が 12 を越える
        ("<path d=\"M-9.8 4H12V9H-9.8z\"/>".to_owned(), Some([-10.0, 4.0, 13.0, 9.0])),
        // 数 1 つが長くても、最も近い f32 で読む
        (format!("<path d=\"M3.{}1 4H13V9H3z\"/>", "0".repeat(900)), own),
        // 自分の箱を作らない要素（display: contents）の変形は使わない
        (format!("<g transform=\"translate(20 20)\" style=\"display:contents\">{r}</g>"), own),
        // 引けない mask・clip-path は、書かなかったのと同じ
        (format!("<g mask=\"url(#none)\" clip-path=\"url(#none)\">{r}</g>"), own),
        // 何も描かない中身・面積 0 の図形
        (String::new(), Some([0.0; 4])),
        ("<rect width=\"3\" height=\"2\" display=\"none\"/>".to_owned(), Some([0.0; 4])),
        ("<path d=\"M3 4.5H9\"/>".to_owned(), Some([0.0; 4])),
        // 回した群の中の面積 0 の図形は、写した箱に面積が付く。群に面積のある図形があれば数えない
        ("<g transform=\"rotate(20)\"><path d=\"M3 4.5H9\"/></g>".to_owned(), Some([1.0, 5.0, 7.0, 8.0])),
        (format!("<g transform=\"scale(-1)scale(-1)\"><path d=\"M3 4.5H90\"/>{r}<path d=\"M3 4.5H90\"/></g>"), own),
        // 決められない：marker・mask を掛けた子
        ("<path d=\"M3 4H9\" marker-end=\"url(#m)\"/>".to_owned(), None),
        (format!("<g mask=\"url(#k)\">{r}</g>"), None),
    ] {
        assert_eq!(
            content_box_of(&doc64("", &format!("{defs}<g filter=\"url(#f)\">{body}</g>"))),
            Some(want),
            "{body}"
        );
    }
    // 決められない：根の座標系では有限でも、写した先で有限でない（直に集めるとき・層を閉じるとき・前後のまとまりを写すとき）
    let wrap =
        |t: &str, n: usize, b: &str| format!("{}{b}{}", format!("<g transform=\"{t}\">").repeat(n), "</g>".repeat(n));
    let far = "<rect width=\"1e38\" height=\"1e38\"/>";
    let huge = wrap("scale(1e30)", 10, far);
    for body in [
        format!("{huge}{r}"),
        format!("{r}{huge}"),
        format!("<g opacity=\".5\">{huge}</g>"),
        wrap("scale(1e30)", 10, &format!("<g opacity=\".5\">{far}</g>")),
    ] {
        let src =
            doc64("", &format!("{defs}{}", wrap("scale(1e-30)", 5, &format!("<g filter=\"url(#f)\">{body}</g>"))));
        assert_eq!(content_box_of(&src), Some(None), "{body}");
    }
    // 決められない使い：filter を掛けた子の外・根の svg・feImage の参照先の中。並びが 2 つ以上なら箱を置かない
    let g = |inner: &str| format!("<g filter=\"url(#f)\">{inner}</g>");
    let nested = content_boxes_of(&doc64("", &format!("{defs}{}", g(&format!("<g filter=\"url(#o)\">{r}</g>")))));
    assert_eq!(nested.iter().filter(|b| b.is_some()).collect::<Vec<_>>(), [&Some(None)]);
    assert_eq!(content_box_of(&doc64("filter=\"url(#f)\"", &format!("{defs}{r}"))), Some(None));
    let target = format!(
        "{defs}<filter id=\"i\"><feImage href=\"#t\"/></filter><defs><g id=\"t\">{}</g></defs><rect width=\"9\" height=\"9\" filter=\"url(#i)\"/>",
        g(r)
    );
    let seen = content_boxes_of(&doc64("", &target));
    assert_eq!(seen.iter().filter(|b| b.is_some()).collect::<Vec<_>>(), [&Some(None)], "{seen:?}");
    for list in ["url(#f) url(#none)", "url(#f) url(#o)", "url(#f) opacity(.5)"] {
        let src = doc64("", &format!("{defs}<g style=\"filter:{list}\">{r}</g>"));
        assert!(content_boxes_of(&src).iter().all(Option::is_none), "{list}");
    }
}

/// 溜めたまとまりを閉じるときに回す手間は、まとまりの数だけ払う：続けて描く図形が 1 つのまとまりになる形（恒等の変形）と、1 つずつ
/// 分かれる形（拡大）を、照明の有無の差で比べる。
#[test]
fn pending_runs_are_paid_one_by_one() {
    const N: u64 = 2_000;
    let work = |fe: &str, k: u32| {
        let shapes = format!("<rect width=\"2\" height=\"2\" transform=\"scale({k})\"/>").repeat(N as usize);
        let src = doc64(
            "",
            &format!(
                "<filter id=\"f\">{fe}</filter><g filter=\"url(#f)\"><g style=\"isolation:isolate\">{shapes}\
                 <rect width=\"2\" height=\"2\" style=\"mix-blend-mode:screen\"/></g></g>"
            ),
        );
        let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
        let mut w = crate::doc::Watch::default();
        d.build_watch(&crate::fuzzing::fuzz_resources(), &Never, &mut w).unwrap();
        w.work
    };
    let more = |k: u32| work("<feDiffuseLighting/>", k) - work("<feFuffuseLighting/>", k);
    let (one, many) = (more(1), more(2));
    assert!(many >= one + 17 * crate::cost::OP_STEP * (N - 1), "{one} {many}");
}

/// 中身の箱を集める手間と確保は、木を作る段の見積もりに入る：宣言の読み直し（パスのデータ・points・変形・viewBox）と、開いた要素
/// ごとの置き場。照明を持たない同じ形との差どうしでも、見積もりの増えは実際の増え以上。1 回の払いは中止の間隔の内。
#[test]
fn content_boxes_are_estimated_and_paid_in_chunks() {
    let many = |n: usize, f: &dyn Fn(usize) -> String| (0..n).map(f).collect::<String>();
    let digits = "9".repeat(30);
    let bodies = [
        ("短い数の多いパス", many(300, &|k| format!("<path d=\"M{k} 1{}\"/>", "h1v1".repeat(40)))),
        ("長い数の多いパス", many(60, &|k| format!("<path d=\"M{k} 1{}\"/>", format!("h.{digits}").repeat(40)))),
        (
            "太さが画面の単位の線",
            format!(
                "<style>path{{d:path(\"M1 1{}\");stroke:red;vector-effect:non-scaling-stroke}}</style>{}",
                "h1v1".repeat(2_000),
                "<path/>".repeat(60)
            ),
        ),
        ("とても長い数", format!("<path d=\"M.{} 1h3v3z\"/>", "3".repeat(300_000))),
        (
            "同じ宣言の多い図形",
            format!("<style>path{{d:path(\"M1 1{}\")}}</style>{}", "h1v1".repeat(200), "<path/>".repeat(400)),
        ),
        ("点の多い折れ線", many(40, &|k| format!("<polyline points=\"{k}{}\"/>", ",1 2,3".repeat(200)))),
        (
            "長い変形の並び",
            many(300, &|k| format!("<g transform=\"translate({k}){}\">", "scale(1)rotate(1)".repeat(20)))
                + &"</g>".repeat(300),
        ),
        ("短い変形", many(900, &|k| format!("<g transform=\"scale(1.{k})\"><rect width=\"2\" height=\"2\"/></g>"))),
        (
            "CSS の変形",
            many(500, &|k| {
                format!(
                    "<rect width=\"2\" height=\"2\" style=\"translate:{k}px;rotate:3deg;scale:2;transform:{}\"/>",
                    "translate(1px)".repeat(9)
                )
            }),
        ),
        (
            "図形の箱で解く変形",
            many(500, &|k| {
                format!(
                    "<rect width=\"2\" height=\"2\" stroke=\"red\" style=\"transform-box:{};transform-origin:50% 1px;transform:{}\"/>",
                    if k % 2 == 0 { "fill-box" } else { "stroke-box" },
                    "translateX(1px)scale(1)".repeat(9)
                )
            }),
        ),
        (
            "奥行きの変形",
            many(500, &|_| {
                format!(
                    "<g style=\"transform:{}\"><rect width=\"2\" height=\"2\"/></g>",
                    "scaleZ(2)translateZ(1px)rotateX(9deg)".repeat(9)
                )
            }),
        ),
        (
            "同じ変形の多い要素",
            format!(
                "<style>g{{transform:{}}}</style>{}",
                "scale(1)rotate(1deg)".repeat(200),
                "<g><path d=\"M1 1h3v3z\"/></g>".repeat(300)
            ),
        ),
        (
            "入れ子の svg",
            "<svg x=\"1.1\" y=\"2\" width=\"9\" height=\"9\" viewBox=\"0 0 7 5\">".repeat(200) + &"</svg>".repeat(200),
        ),
        ("深い群", "<g>".repeat(900) + "<rect width=\"3\" height=\"3\"/>" + &"</g>".repeat(900)),
        (
            "use の写し",
            format!(
                "<defs><g id=\"g\"><path d=\"M1 1h3v3z\"/><svg width=\"3\" height=\"3\"><circle r=\"3\"/></svg></g></defs>{}",
                many(500, &|k| format!("<use href=\"#g\" x=\"{k}\" transform=\"scale(.5)\"/>"))
            ),
        ),
        (
            "描かない入れ物の中のグラデーションの鎖",
            format!(
                "<defs>{}</defs><rect width=\"3\" height=\"3\" fill=\"url(#a0)\"/>",
                many(300, &|k| { format!("<g><g><g><radialGradient id=\"a{k}\" href=\"#a{}\"/></g></g></g>", k + 1) })
            ),
        ),
        (
            "描かない入れ物の中の clipPath の鎖",
            format!(
                "<defs>{}</defs><rect width=\"3\" height=\"3\" clip-path=\"url(#a0)\"/>",
                many(300, &|k| {
                    format!(
                        "<g><g><clipPath id=\"a{k}\" clip-path=\"url(#a{})\"><path d=\"M1 1h3v3z\"/></clipPath></g></g>",
                        k + 1
                    )
                })
            ),
        ),
        (
            "閉じるまで溜まるまとまり",
            format!(
                "<g transform=\"rotate(9)\" style=\"isolation:isolate\">{}</g>",
                many(900, &|k| {
                    let at = ["", "opacity=\".5\"", "style=\"mix-blend-mode:screen\"", "transform=\"scale(2)\""][k % 4];
                    format!("<rect width=\"2\" height=\"2\" {at}/>")
                })
            ),
        ),
        (
            "閉じるまで溜まる、変形だけの図形",
            format!(
                "<g style=\"isolation:isolate\">{}<rect width=\"2\" height=\"2\" style=\"mix-blend-mode:screen\"/></g>",
                many(4_000, &|k| format!("<rect width=\"2\" height=\"2\" transform=\"scale({})\"/>", 2 + k % 2))
            ),
        ),
        ("層の入れ子", "<g opacity=\".5\"><rect width=\"3\" height=\"3\"/>".repeat(300) + &"</g>".repeat(300)),
        (
            "層かもしれない群の入れ子",
            "<svg width=\"9\" height=\"9\" style=\"isolation:isolate\"><rect width=\"3\" height=\"3\"/>".repeat(200)
                + "<rect width=\"3\" height=\"3\" style=\"mix-blend-mode:screen\"/>"
                + &"<rect width=\"3\" height=\"3\"/></svg>".repeat(200),
        ),
    ];
    for (name, body) in bodies {
        let run = |fe: &str| {
            let src = doc64("", &format!("<filter id=\"f\">{fe}</filter><g filter=\"url(#f)\">{body}</g>"));
            let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
            let est = d
                .estimate_build_watch(&crate::fuzzing::fuzz_resources(), &Never, &mut crate::doc::Watch::default())
                .unwrap();
            let mut w = crate::doc::Watch::default();
            d.build_watch(&crate::fuzzing::fuzz_resources(), &Never, &mut w).unwrap();
            assert!(w.work <= est.work, "{name}：手間 {} > 見積もり {}", w.work, est.work);
            assert!(w.peak <= est.peak_bytes, "{name}：確保 {} > 見積もり {}", w.peak, est.peak_bytes);
            assert!(w.max_spend < crate::budget::CANCEL_INTERVAL, "{name}：1 回の払い {}", w.max_spend);
            (est, w)
        };
        // 同じ長さの、照明でない要素
        let (lit, plain) = (run("<feDiffuseLighting/>"), run("<feFuffuseLighting/>"));
        let (est, real) = (lit.0.work - plain.0.work, lit.1.work.saturating_sub(plain.1.work));
        assert!(real <= est, "{name}：手間の増え {real} > 見積もりの増え {est}");
        let (est, more) = (lit.0.peak_bytes - plain.0.peak_bytes, lit.1.peak.saturating_sub(plain.1.peak));
        assert!(more <= est, "{name}：確保の増え {more} > 見積もりの増え {est}");
        assert!(real > 0, "{name}：中身の箱を集めていない");
    }
}

/// 決まった形の書き方かを見る走査（α が 0 に丸まる色。属性だけ）は、木の段の見積もりの内。長い値でも、1 回の払いは中止の間隔の内。
#[test]
fn reading_clear_colors_is_estimated() {
    let color = |pad: usize| format!("rgb(255 {}128 40 / .0019)", " ".repeat(pad));
    let (long, short) = (color(300_000), color(60));
    let one = |c: &str| format!("<feDiffuseLighting lighting-color=\"{c}\"/>");
    for (name, body) in [
        ("長い色", format!("<filter id=\"f\">{}</filter>", one(&long))),
        ("長い color", format!("<g color=\"{long}\"><filter id=\"f\">{}</filter></g>", one("currentColor"))),
        ("多い色", format!("<filter id=\"f\">{}</filter>", one(&short).repeat(900))),
        ("多い color", format!("<g color=\"{short}\">").repeat(900) + &"</g>".repeat(900)),
        (
            "use の写し",
            format!("<defs><g id=\"g\" color=\"{}\"/></defs>{}", color(3_000), "<use href=\"#g\"/>".repeat(900)),
        ),
    ] {
        let src = doc64("", &(body + "<rect width=\"9\" height=\"9\" filter=\"url(#f)\"/>"));
        let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
        let est = d
            .estimate_build_watch(&crate::fuzzing::fuzz_resources(), &Never, &mut crate::doc::Watch::default())
            .unwrap();
        let mut w = crate::doc::Watch::default();
        d.build_watch(&crate::fuzzing::fuzz_resources(), &Never, &mut w).unwrap();
        assert!(w.work <= est.work, "{name}：手間 {} > 見積もり {}", w.work, est.work);
        assert!(w.max_spend < crate::budget::CANCEL_INTERVAL, "{name}：1 回の払い {}", w.max_spend);
    }
}

/// 照明のない文書は、α が 0 に丸まる色の書き方を見る走査を払わない：値の書き方だけが違う（同じ長さ・同じ字句の数の）2 つの文書で、
/// 読む段と木を作る段の手間が同じ。照明があれば違う。
#[test]
fn clear_colors_cost_nothing_without_lighting() {
    let work = |fe: &str, alpha: &str| {
        let color = format!("rgb(255 {}128 40 / {alpha})", " ".repeat(3_000));
        let src = doc64(
            &format!("color=\"{color}\""),
            &format!(
                "<filter id=\"f\" lighting-color=\"{color}\">{fe}</filter><rect width=\"9\" height=\"9\" filter=\"url(#f)\"/>"
            ),
        );
        let mut read = crate::doc::Watch::default();
        let d =
            crate::doc::parse_watch(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never, &mut read).unwrap();
        let est = d.estimate_build(&crate::fuzzing::fuzz_resources(), &Never).unwrap();
        let mut w = crate::doc::Watch::default();
        d.build_watch(&crate::fuzzing::fuzz_resources(), &Never, &mut w).unwrap();
        (read.work, est.work, w.work)
    };
    assert_eq!(work("<feOffset/>", ".0019"), work("<feOffset/>", ".0029"));
    let (clear, faint) = (work("<feDiffuseLighting/>", ".0019"), work("<feDiffuseLighting/>", ".0029"));
    assert!(clear.2 > faint.2, "{clear:?} {faint:?}");
}

/// 枠を決める手間は計画の見積もりに入る：プリミティブの多い照明の filter（要素を指す feImage の層のある形も）でも、計画の手間は
/// 見積もりの内。入力の多い feMerge でも、1 回の払いは中止の間隔の内。
#[test]
fn deciding_the_frames_is_estimated_and_paid_in_chunks() {
    let lit = diffuse("", FAR);
    let shifts = "<feOffset/>".repeat(400);
    let merge = |n: usize| format!("<feMerge>{}</feMerge>", "<feMergeNode/>".repeat(n));
    let image = "<feImage href=\"#e\" result=\"i\"/>";
    for (name, body) in [
        ("多い段", format!("{shifts}{lit}")),
        ("feImage の層", format!("{image}{shifts}{lit}")),
        ("feImage の層 8 つ", format!("{}{shifts}{lit}", image.repeat(8))),
        // 枠を 2 度決める形（feTile の折り返し）
        ("feImage の層 30 と折り返し", format!("{}<feTile/>{shifts}{lit}", image.repeat(30))),
        ("多い入力", format!("{}{lit}", merge(8_192))),
    ] {
        let src = doc64(
            "",
            &format!(
                "<filter id=\"f\">{body}</filter><defs><rect id=\"e\" width=\"4\" height=\"4\"/></defs><rect width=\"9\" height=\"9\" filter=\"url(#f)\"/>"
            ),
        );
        let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
        let t = d.build(&crate::fuzzing::fuzz_resources(), &Never).unwrap();
        let (mut ew, mut pw) = (crate::doc::Watch::default(), crate::doc::Watch::default());
        let est = t.estimate_watch(&RenderOptions::DEFAULT, &Never, &mut ew).unwrap();
        t.plan_watch(&RenderOptions::DEFAULT, Quality::DEFAULT, &Never, &mut pw).unwrap();
        assert!(pw.work <= est.plan.work, "{name}：{} > 見積もり {}", pw.work, est.plan.work);
        for w in [&ew, &pw] {
            assert!(w.max_spend < crate::budget::CANCEL_INTERVAL, "{name}：1 回の払い {}", w.max_spend);
        }
    }
}

/// 範囲の見積もり自身の払いは、照明の文書でも見積もりが `estimate_work` と比べる上限（`region_self`）の内。
#[test]
fn lighting_region_estimates_fit_their_own_bound() {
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
            PixelRect { x: w / 3, y: h / 4, width: w / 3 + 1, height: h / 2 + 1 },
            PixelRect { x: w - 1, y: h - 1, width: 1, height: 1 },
        ] {
            let mut watch = crate::doc::Watch::default();
            plan.estimate_region_watch(rect, &Never, &mut watch).unwrap();
            assert!(watch.work <= tot.region_self, "{k} 件目 {rect:?}：{} > 上限 {}", watch.work, tot.region_self);
        }
    }
}

/// 計画の表：見積もりは照明 1 つに 14、実際は作れたものだけ（あふれる値は足さない）。光源のない照明は見積もりにも入らない。
#[test]
fn lighting_tables_fit_their_estimate() {
    let one = |m: &str| {
        let (est, real, _) = sizes(&doc64(
            "",
            &format!("<filter id=\"f\">{m}</filter><rect width=\"9\" height=\"9\" filter=\"url(#f)\"/>"),
        ));
        (est, real)
    };
    let d = diffuse("", FAR);
    assert_eq!(one(&d), (14, 14));
    assert_eq!(one(&[d.clone(), specular("", FAR)].concat()), (28, 28));
    assert_eq!(one(&diffuse("", "<feSpotLight x=\"3e38\" pointsAtX=\"-3e38\"/>")), (14, 0));
    assert_eq!(one(&diffuse("", "")), (0, 0));
    for src in docs() {
        let (est, real, _) = sizes(&src);
        assert!(real <= est, "{real} > {est}：{src}");
    }
}

/// 描く手間は部分領域の面積に比例し、鏡面とスポットは冪の分だけ重い。
#[test]
fn lighting_work_grows_with_the_area_and_the_powers() {
    let est = |prim: &str, side: u32| {
        sizes(&format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{side}\" height=\"{side}\"><filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"{side}\" height=\"{side}\" {SRGB}>{prim}</filter>\
             <rect width=\"{side}\" height=\"{side}\" fill=\"#2060a0\" filter=\"url(#f)\"/></svg>"
        ))
        .2
    };
    let spot = "<feSpotLight z=\"9\" pointsAtX=\"40\"/>";
    let (d, s, both) = (diffuse("", FAR), specular("", FAR), specular("", spot));
    let (a, b, c) = (est(&d, 200), est(&s, 200), est(&both, 200));
    assert!(a < b && b < c, "{a} {b} {c}");
    let pow = crate::cost::POW * 200 * 200;
    assert!(b - a >= pow && c - b >= pow, "{a} {b} {c}");
    let large = est(&d, 400);
    assert!(large > a * 3 && large < a * 5, "{a} {large}");
}
