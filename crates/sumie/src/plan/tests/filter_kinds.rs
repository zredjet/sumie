//! filter のプリミティブの 17 の種類のどれも、木 → 計画 → 描く の種類ごとの腕を持つこと（M4 の単位 E2 の足場）。`filter` の
//! `_ =>` の腕は知らない種類を黙って受ける（透明・手間 0・入りに要る範囲なし）ので、種類を足して腕を忘れると、絵が欠けるか
//! 見積もりが足りなくなる。

use super::*;
use crate::filter::{self, Back, Final};
use crate::raster::PixelBox;
use crate::tree::filter as tf;

/// 種類の番号の順の、例の要素・入りの数（2 つなら SourceGraphic と前のプリミティブ `b`）・自分の区画に値を置くか（置かない
/// ものは、入りの元・決まった色・色の段の連鎖を遅れた値として持つ）。
const KINDS: [(u8, &str, usize, bool); 17] = [
    (tf::P_BLEND, r#"<feBlend in="SourceGraphic" in2="b" mode="multiply"/>"#, 2, true),
    (tf::P_COLOR_MATRIX, r#"<feColorMatrix in="SourceGraphic" type="saturate" values=".5"/>"#, 1, false),
    (
        tf::P_COMPONENT_TRANSFER,
        r#"<feComponentTransfer in="SourceGraphic"><feFuncR type="linear" slope=".5"/></feComponentTransfer>"#,
        1,
        false,
    ),
    (tf::P_COMPOSITE, r#"<feComposite in="SourceGraphic" in2="b" operator="xor"/>"#, 2, true),
    (tf::P_CONVOLVE, r#"<feConvolveMatrix in="SourceGraphic" kernelMatrix="1 2 1 2 4 2 1 2 1"/>"#, 1, true),
    (
        tf::P_DIFFUSE,
        r#"<feDiffuseLighting in="SourceGraphic" surfaceScale="3"><feDistantLight azimuth="45" elevation="30"/></feDiffuseLighting>"#,
        1,
        true,
    ),
    (
        tf::P_DISPLACEMENT,
        r#"<feDisplacementMap in="SourceGraphic" in2="b" scale="9" xChannelSelector="R" yChannelSelector="G"/>"#,
        2,
        true,
    ),
    (tf::P_DROP_SHADOW, r#"<feDropShadow in="SourceGraphic" dx="2" dy="1" stdDeviation="1"/>"#, 1, true),
    (tf::P_FLOOD, r##"<feFlood flood-color="#38c"/>"##, 0, false),
    (tf::P_BLUR, r#"<feGaussianBlur in="SourceGraphic" stdDeviation="2"/>"#, 1, true),
    (tf::P_IMAGE, r##"<feImage href="#t"/>"##, 0, true),
    (tf::P_MERGE, r#"<feMerge><feMergeNode in="SourceGraphic"/><feMergeNode in="b"/></feMerge>"#, 2, true),
    (tf::P_MORPHOLOGY, r#"<feMorphology in="SourceGraphic" radius="2"/>"#, 1, true),
    (tf::P_OFFSET, r#"<feOffset in="SourceGraphic" dx="3" dy="2"/>"#, 1, false),
    (
        tf::P_SPECULAR,
        r#"<feSpecularLighting in="SourceGraphic" specularExponent="5"><fePointLight x="20" y="10" z="12"/></feSpecularLighting>"#,
        1,
        true,
    ),
    (tf::P_TILE, r#"<feTile in="b"/>"#, 1, false),
    (tf::P_TURBULENCE, r#"<feTurbulence baseFrequency=".08" numOctaves="2"/>"#, 0, true),
];

/// 例の文書：`b`（ずらした中身）のあとに例の要素を置いた filter を、半透明の図形の群（変形 `t`）に掛ける。
fn doc(t: &str, attrs: &str, el: &str) -> String {
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"48\" height=\"40\"><defs>\
         <rect id=\"t\" x=\"4\" y=\"4\" width=\"20\" height=\"14\" fill=\"#c33\"/>\
         <filter id=\"f\" {attrs}><feOffset in=\"SourceGraphic\" dx=\"1\" dy=\"2\" width=\"70%\" result=\"b\"/>{el}</filter></defs>\
         <g transform=\"{t}\"><g filter=\"url(#f)\"><rect x=\"9\" y=\"8\" width=\"24\" height=\"19\" fill=\"#f40\" fill-opacity=\".7\"/>\
         <circle cx=\"30\" cy=\"24\" r=\"9\" fill=\"#14f\"/></g></g></svg>"
    )
}

/// 文書の木。
fn tree(src: &str) -> Tree {
    let d = crate::doc::parse(src.as_bytes(), &crate::ParseOptions::DEFAULT, &Never).unwrap();
    d.build(&crate::Resources::NONE, &Never).unwrap()
}

/// 例の要素は種類の番号の順にそろい、表の種類のすべてを含み、どの種類の文書も断らない。
#[test]
fn every_kind_is_listed_and_built() {
    assert_eq!(KINDS.len(), tf::PRIMS.len());
    for (i, (kind, el, ..)) in KINDS.iter().enumerate() {
        assert_eq!(usize::from(*kind), i + 1);
        let name = el.split(['<', ' ', '>']).nth(1).unwrap();
        assert_eq!(tf::primitive_kind(name.as_bytes()), Some(*kind), "{name}");
        assert!(!tree(&doc("", "", el)).prims.as_slice().is_empty(), "{name}");
    }
}

/// どの種類も、計画で空の種類にならず・区域と値を持ち（区画に置く種類は自分の区画も）・描く手間が 0 でなく・入りのどれにも
/// 要る範囲を渡す（計画・Chrome の境・描く段の後ろ向き）。
#[test]
fn every_kind_has_its_arms() {
    for (_, el, inputs, own) in KINDS {
        for t in ["", "rotate(20 24 20)"] {
            let plan = tree(&doc(t, "", el)).plan(&RenderOptions::DEFAULT, &Never).unwrap();
            let (prims, ins) = (plan.fprims.as_slice(), plan.finputs.as_slice());
            let last = prims.len() - 1;
            let p = prims[last];
            assert_ne!(p.kind, filter::K_EMPTY, "{el}");
            assert!(!p.zone.is_empty(), "{el}：区域が空");
            assert_ne!(p.vbase, filter::V_EMPTY, "{el}：値がない");
            let placed = p.vbase == filter::V_SLOT && p.vsrc as usize == last;
            assert_eq!(placed, own, "{el}：区画に置くか");
            assert_eq!(p.slot != filter::NO_SLOT, own, "{el}：区画");
            // 描く手間（最後の写しを除く）：区画に置く種類は、前のプリミティブだけのときより区域の画素の数を超えて増える
            let none = Final { out: PixelBox::EMPTY, inv: None, copy: filter::COPY_SIXTEENTHS, tight: filter::GEOM };
            let whole = filter::work_of(prims, ins, prims, &none);
            let before = filter::work_of(&prims[..last], ins, prims, &none);
            assert!(!own || whole - before > p.zone.area(), "{el}：手間 {whole}・{before}");
            // 後ろ向き
            let b = crate::budget::Budget::new(crate::error::Stage::Plan, u64::MAX, u64::MAX, &Never);
            for mode in [Back::Sub, Back::Bound, Back::Paint, Back::Zone] {
                let mut needs = vec![PixelBox::EMPTY; prims.len()];
                let src = filter::backward(prims, ins, p.zone, mode, needs.as_mut_slice(), &b).unwrap();
                assert_eq!(!src.is_empty(), inputs > 0, "{el}：{mode:?} の中身の要る範囲");
                // 影の側に要る範囲を渡さない決め（Back::Paint）は、`b` を読まない feDropShadow だけ
                let reads_b = el.contains("in=\"b\"") || el.contains("in2=\"b\"");
                assert_eq!(!needs[0].is_empty(), reads_b, "{el}：{mode:?} の `b` の要る範囲");
            }
        }
    }
}

/// 計画の f32 の表：作るとちょうど `table_len` 個で、手間が `table_work` の内で、計画の FE が置いた値が、幾何と同じ座標系・単位・
/// 領域から作り直した値とビットで同じ。3 種は単位と領域を計画のプリミティブに残し、照明は法線の枠を持つ。
#[test]
fn tables_are_exact_and_built_in_the_frame_of_the_geometry() {
    let near = |a: [f64; 4], b: [f64; 4]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-6);
    let mut tables = 0;
    for (kind, el, ..) in KINDS {
        // 格子は変形そのもの、局所の面は `fx_geo` の決めた座標系（計画の FE がほかの座標系で表を作れば違う値になる）
        for (t, grid) in [
            ("", Some(Transform::IDENTITY)),
            ("matrix(-1.5 0 0 1.25 50 -3)", Some(Transform { a: -1.5, b: 0.0, c: 0.0, d: 1.25, e: 50.0, f: -3.0 })),
            ("rotate(20 24 20) scale(1.5 1.25)", None),
            ("skewX(25)", None),
        ] {
            for obb in [false, true] {
                let name = format!("{el}・{t}・{obb}");
                let tree = tree(&doc(t, if obb { "primitiveUnits=\"objectBoundingBox\"" } else { "" }, el));
                let plan = tree.plan(&RenderOptions::DEFAULT, &Never).unwrap();
                let mut p = *plan.fprims.as_slice().last().unwrap();
                let b = crate::budget::Budget::new(crate::error::Stage::Plan, u64::MAX, u64::MAX, &Never);
                let geo = crate::plan::fx::fx_geo(&tree, 0, &crate::plan::DrawFrame::canvas(1.0), &b).unwrap();
                let (m, ms) = grid.map_or((geo.m().unwrap(), geo.morph()), |m| (m, [m.a, m.d]));
                assert_eq!(grid.is_some(), matches!(geo, crate::plan::fx::FxGeo::Grid { .. }), "{name}");
                let cx = filter::PrimCx::of(&p, &m, ms);
                let later = [filter::K_DISP, filter::K_LIGHT, filter::K_TURB].contains(&p.kind);
                if later {
                    // 中身の外接矩形は (9, 8)〜(39, 33)、filter の領域は既定（−10%・120%）
                    let unit = if obb { [9.0, 8.0, 30.0, 25.0] } else { [0.0, 0.0, 1.0, 1.0] };
                    // 表を持たない feDisplacementMap は、単位の欄を区域を決める段で使い回す（`filter::disp`）
                    assert!(p.kind == filter::K_DISP || near(cx.unit, unit), "{name}：{:?}", cx.unit);
                    assert!(near(cx.region, [6.0, 5.5, 42.0, 35.5]), "{name}：{:?}", cx.region);
                }
                if p.kind == filter::K_LIGHT {
                    assert!(!p.tile.is_empty(), "{name}：法線の枠がない");
                }
                if [filter::K_CONV, filter::K_LIGHT].contains(&p.kind) {
                    assert_ne!(p.mid_slot, filter::NO_SLOT, "{name}：入りを写す区画がない");
                }
                let len = filter::table_len(&p) as usize;
                if len == 0 {
                    continue;
                }
                tables += 1;
                assert_ne!(p.aux, filter::TABLE_VOID, "{name}：表を作れない（長さが違う場合も）");
                let at = p.aux as usize;
                // 木のプリミティブの番号（`b` の次）
                p.aux = 1;
                assert_eq!(tree.prims.as_slice()[1].kind, kind);
                let mut out = crate::mem::MVec::with_capacity(&b, len).unwrap();
                let w0 = b.work();
                assert!(filter::build_table(&tree, &p, &cx, &mut out, &b).unwrap(), "{name}");
                assert!(b.work() - w0 <= filter::table_work(&p), "{name}：手間 {}", b.work() - w0);
                let bits = |v: &[f32]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
                assert_eq!(bits(out.as_slice()), bits(&plan.fkernels.as_slice()[at..at + len]), "{name}");
            }
        }
    }
    assert!(tables > 0);
}

/// 領域の右下があふれて ∞ になる filter（`width="1e308"` の objectBoundingBox）でも、[`filter::PrimCx`] の値は f32 に丸めて有限。
#[test]
fn frames_of_overflowing_regions_are_finite() {
    for (kind, el, ..) in KINDS {
        let plan =
            tree(&doc("", "width=\"1e308\" height=\"1e308\"", el)).plan(&RenderOptions::DEFAULT, &Never).unwrap();
        let p = plan.fprims.as_slice().last().unwrap();
        if ![tf::P_DISPLACEMENT, tf::P_DIFFUSE, tf::P_SPECULAR, tf::P_TURBULENCE].contains(&kind) {
            continue;
        }
        assert_eq!(p.color[2], f64::INFINITY, "{el}：試験の形があふれていない");
        let cx = filter::PrimCx::of(p, &Transform::IDENTITY, [1.0; 2]);
        // あふれた領域を既定にした部分領域は空（None）
        let (r, s) = (cx.region, cx.sub.unwrap_or([0.0; 4]));
        for v in [cx.unit, r, s, [r[2] - r[0], r[3] - r[1], s[2] - s[0], s[3] - s[1]]].concat() {
            assert!((v as f32).is_finite(), "{el}：{cx:?}");
        }
    }
}

/// 木 `tree` を見積もりの内で計画して描け、乱数の範囲 `n` 個の描画が全体の切り出しと同じことを確かめ、全体の絵を返す。
fn draws_within_estimates(name: &str, tree: &Tree, r: &mut Rng, n: u32) -> Vec<u8> {
    let opts = RenderOptions::DEFAULT;
    let est = tree.estimate(&opts, &Never).unwrap();
    let plan = tree.plan(&opts, &Never).unwrap_or_else(|e| panic!("{name}：{e:?}"));
    assert!(plan.held_bytes() <= est.plan.result_bytes, "{name}");
    let (w, h) = (plan.width, plan.height);
    let part = |rect: PixelRect| {
        let e = plan.estimate_region(rect, &Never).unwrap();
        assert!(e.work <= est.render.work && e.peak_bytes <= est.render.peak_bytes, "{name}");
        let mut px = vec![7u8; (rect.width * rect.height * 4) as usize];
        let stride = (rect.width * 4) as usize;
        let mut map = PixmapMut::new(&mut px, rect.width, rect.height, stride).unwrap();
        plan.render_region(rect, &mut map, &Never).unwrap_or_else(|e| panic!("{name}：{e:?}"));
        px
    };
    let full = part(PixelRect { x: 0, y: 0, width: w, height: h });
    for _ in 0..n {
        let (x, y) = (r.i(u64::from(w)) as u32, r.i(u64::from(h)) as u32);
        let rw = 1 + r.i(u64::from(w - x)) as u32;
        let rh = 1 + r.i(u64::from(h - y)) as u32;
        let px = part(PixelRect { x, y, width: rw, height: rh });
        for yy in 0..rh {
            let a = (((y + yy) * w + x) * 4) as usize;
            let b = (yy * rw * 4) as usize;
            let n = (rw * 4) as usize;
            assert_eq!(&full[a..a + n], &px[b..b + n], "{name}：({x}, {}) 幅 {rw}", y + yy);
        }
    }
    full
}

/// どの種類も、見積もりの内で計画して描け、範囲の描画が全体の切り出しと同じ（格子・反転と拡大・局所の面、primitiveUnits の両方、
/// 両方の色の空間）。
#[test]
fn every_kind_stays_within_estimates_and_matches_regions() {
    let mut r = Rng(0x5eed_e2f0_0001);
    for (_, el, ..) in KINDS {
        for t in ["", "matrix(-1.5 0 0 1.25 50 -3)", "rotate(20 24 20)"] {
            for attrs in ["", "primitiveUnits=\"objectBoundingBox\"", "color-interpolation-filters=\"sRGB\""] {
                let name = format!("{el}・{t}・{attrs}");
                let full = draws_within_estimates(&name, &tree(&doc(t, attrs, el)), &mut r, 4);
                // objectBoundingBox の単位では、数が外接矩形の大きさ倍になる（ずらしやぼかしが絵を領域の外へ出しうる）
                assert!(attrs.contains("objectBoundingBox") || full.iter().any(|&v| v != 0), "{name}：何も描かない");
            }
        }
    }
}

/// 局所の面の最後の写し（ADR-246）の重みの選び方は、描く範囲に依らない：縮む面（倍率が 0.8 を下回る。縁を部分領域で切る）・その
/// 縁の近く・直角・ほとんど整数の移動（最近傍の窓の内と外）・pattern のタイルの中と、最後の値の種類（中身・ずらし・ぼかし・タイル・重ね・色の段 1 つと 32 段・要素を指す
/// feImage だけと、それを通したもの・linearRGB）のどの組でも、範囲の描画が全体の切り出しと同じ。
#[test]
fn last_copies_match_regions() {
    let mut r = Rng(0x5eed_e2f0_0002);
    let el = "<rect id=\"q\" x=\"3\" y=\"2\" width=\"30\" height=\"24\" fill=\"#849\"/>";
    let long = "<feColorMatrix type=\"hueRotate\" values=\"11\"/>".repeat(32);
    let ends = [
        "<feMerge><feMergeNode/></feMerge>",
        "<feOffset dx=\"2.4\" dy=\"-1.3\"/>",
        "<feGaussianBlur stdDeviation=\"1.2\"/>",
        "<feOffset x=\"12\" y=\"8\" width=\"9\" height=\"7\"/><feTile/>",
        "<feGaussianBlur stdDeviation=\"2\"/><feBlend in2=\"SourceGraphic\" mode=\"multiply\"/>",
        "<feColorMatrix type=\"saturate\" values=\".3\"/>",
        &long,
        "<feImage href=\"#q\"/>",
        "<feImage href=\"#q\"/><feOffset/>",
        "<feTurbulence baseFrequency=\".2\" color-interpolation-filters=\"linearRGB\"/>",
    ];
    let turns = [
        "rotate(17 24 20)",
        "rotate(90 24 20)",
        "translate(-6 0) skewX(30)",
        "translate(-4 0) skewX(21.2)",
        "translate(6 4) scale(1 .5) rotate(45 25 20)",
        "translate(3 -2) rotate(.05)",
        "matrix(1 -.0001 .0001 1 0 0)",
        "rotate(.03 24 20)",
    ];
    for end in ends {
        for t in turns {
            for tile in [false, true] {
                let body = format!(
                    "<g transform=\"{t}\"><g filter=\"url(#f)\"><rect x=\"8\" y=\"6\" width=\"28\" height=\"22\" fill=\"#c30\"/>\
                     <circle cx=\"20\" cy=\"16\" r=\"6\" fill=\"#06c\" fill-opacity=\".7\"/></g></g>"
                );
                let body = if tile {
                    format!(
                        "<pattern id=\"p\" patternUnits=\"userSpaceOnUse\" width=\"48\" height=\"40\">{body}</pattern>\
                         <rect width=\"48\" height=\"40\" fill=\"url(#p)\"/>"
                    )
                } else {
                    body
                };
                let svg = format!(
                    "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"48\" height=\"40\"><defs>{el}<filter id=\"f\" \
                     filterUnits=\"userSpaceOnUse\" x=\"5\" y=\"4\" width=\"34\" height=\"27\" \
                     color-interpolation-filters=\"sRGB\">{end}</filter></defs>{body}</svg>"
                );
                let name = format!("{end}・{t}・タイル {tile}");
                let full = draws_within_estimates(&name, &tree(&svg), &mut r, 6);
                assert!(full.iter().any(|&v| v != 0), "{name}：何も描かない");
            }
        }
    }
}
