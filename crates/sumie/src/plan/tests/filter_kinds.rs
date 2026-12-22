//! filter のプリミティブの 17 の種類のどれも、木 → 計画 → 描く の種類ごとの腕を持つこと（M4 の単位 E2 の足場）。`filter` の
//! `_ =>` の腕は知らない種類を黙って受ける（透明・手間 0・入りに要る範囲なし）ので、種類を足して腕を忘れると、絵が欠けるか
//! 見積もりが足りなくなる。まだ描かない種類（`tree::filter::drawn` が偽）も、断らない口（`build_watch_filters`）で作って確かめる。

use super::*;
use crate::error::{Error, Feature, Later};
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

/// まだ描かない filter を断らずに作った木。
fn free(src: &str) -> Tree {
    let d = crate::doc::parse(src.as_bytes(), &crate::ParseOptions::DEFAULT, &Never).unwrap();
    let mut w = crate::doc::Watch::default();
    d.build_watch_filters(&crate::Resources::NONE, &Never, &mut w, None).unwrap()
}

/// 例の要素は種類の番号の順にそろい、描く種類の文書は断らず、まだ描かない種類の文書は断る。
#[test]
fn kinds_are_listed_and_refused_until_drawn() {
    for (i, (kind, el, ..)) in KINDS.iter().enumerate() {
        assert_eq!(usize::from(*kind), i + 1);
        let name = el.split(['<', ' ', '>']).nth(1).unwrap();
        assert_eq!(tf::primitive_kind(name.as_bytes()), Some(*kind), "{name}");
        let src = doc("", "", el);
        let d = crate::doc::parse(src.as_bytes(), &crate::ParseOptions::DEFAULT, &Never).unwrap();
        match d.build(&crate::Resources::NONE, &Never) {
            Ok(_) => assert!(tf::drawn(*kind), "{name}"),
            Err(Error::Unsupported(u)) => {
                assert!(u.feature == Feature::NotYet(Later::Filter) && !tf::drawn(*kind), "{name}：{u:?}");
            }
            Err(e) => panic!("{name}：{e:?}"),
        }
    }
}

/// どの種類も、計画で空の種類にならず・区域と値を持ち（区画に置く種類は自分の区画も）・描く手間が 0 でなく・入りのどれにも
/// 要る範囲を渡す（計画・Chrome の境・描く段の後ろ向き）。
#[test]
fn every_kind_has_its_arms() {
    for (_, el, inputs, own) in KINDS {
        for t in ["", "rotate(20 24 20)"] {
            let plan = free(&doc(t, "", el)).plan(&RenderOptions::DEFAULT, &Never).unwrap();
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
            let none = Final { out: PixelBox::EMPTY, inv: None };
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

/// どの種類も、見積もりの内で計画して描け、範囲の描画が全体の切り出しと同じ（格子・反転と拡大・局所の面、primitiveUnits の両方、
/// 両方の色の空間）。
#[test]
fn every_kind_stays_within_estimates_and_matches_regions() {
    let mut r = Rng(0x5eed_e2f0_0001);
    for (_, el, ..) in KINDS {
        for t in ["", "matrix(-1.5 0 0 1.25 50 -3)", "rotate(20 24 20)"] {
            for attrs in ["", "primitiveUnits=\"objectBoundingBox\"", "color-interpolation-filters=\"sRGB\""] {
                let name = format!("{el}・{t}・{attrs}");
                let tree = free(&doc(t, attrs, el));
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
                // objectBoundingBox の単位では、数が外接矩形の大きさ倍になる（ずらしやぼかしが絵を領域の外へ出しうる）
                assert!(attrs.contains("objectBoundingBox") || full.iter().any(|&v| v != 0), "{name}：何も描かない");
                for _ in 0..4 {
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
            }
        }
    }
}
