#![allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::indexing_slicing, clippy::float_cmp)]

use super::*;
use crate::cancel::Never;

fn read(src: &str) -> Option<Shape> {
    let b = crate::budget::Budget::new(crate::error::Stage::Parse, u64::MAX, u64::MAX, &Never);
    let cx = ShapeCx { math_at: MathAt::shape(true, false), sides: (100.0, 100.0) };
    read_clip_shape(src.as_bytes(), Span::new(0, src.len()), &cx, &b).unwrap()
}

/// Chrome 158 が有効にする形と無効にする形（scratchpad の 72 通りの照らし。ADR-130）。読めない有効な形（calc など）は None。
#[test]
fn shapes_follow_chrome_validity() {
    let valid = [
        "circle()",
        "circle(10px)",
        "circle(10%)",
        "circle(closest-side)",
        "circle(farthest-side)",
        "circle(at 50% 50%)",
        "circle(10px at left)",
        "circle(10px at left top)",
        "circle(10px at top left)",
        "circle(10px at left 10px top 5px)",
        "circle(10px at 10px top)",
        "circle(10px at center)",
        "circle(at right 5px bottom 5px)",
        "ellipse()",
        "ellipse(10px 20px)",
        "ellipse(closest-side farthest-side)",
        "ellipse(10px 20px at 30px 40px)",
        "inset(10px)",
        "inset(10px 20px)",
        "inset(1px 2px 3px)",
        "inset(1px 2px 3px 4px)",
        "inset(10px round 5px)",
        "inset(10px round 5px 10px / 3px)",
        "inset(-5px)",
        "inset(10% round 50%)",
        "rect(1px 2px 3px 4px)",
        "rect(auto auto auto auto)",
        "rect(1px 2px 3px 4px round 2px)",
        "xywh(1px 2px 3px 4px)",
        "xywh(1px 2px 3px 4px round 1px)",
        "polygon(0 0, 10px 0, 10px 10px)",
        "polygon(evenodd, 0 0, 10px 0, 10px 10px)",
        "polygon(nonzero, 0 0, 10px 0, 10px 10px)",
        "polygon(0 0)",
        "polygon(0 0, 10px 0)",
        "path('M0 0H10V10Z')",
        "path(evenodd, 'M0 0H10V10Z')",
        "path(nonzero,'M0 0H10V10Z')",
        "circle(10px) fill-box",
        "fill-box circle(10px)",
        "fill-box",
        "margin-box",
        "circle(10px) margin-box",
        "circle(10px) padding-box",
        "circle(10PX)",
        "CIRCLE(10px)",
        "circle( 10px )",
        "circle(0)",
        "inset(0)",
        "circle(calc(10px + 5%))",
        "circle(min(10px, 5%))",
        "circle(calc(-1px))",
        "circle(calc(1px) at calc(1px) calc(1%))",
        "xywh(1px 2px calc(-3px) 4px)",
        "polygon(calc(1px) 0, min(10px, 5%) calc(0px), 10px 10px)",
    ];
    for v in valid {
        assert!(read(v).is_some(), "{v}");
    }
    let invalid = [
        "circle(closest-corner)",
        "circle(farthest-corner)",
        "circle(-1px)",
        "circle(10px at left 10px top)",
        "ellipse(10px)",
        "inset(10px round -5px)",
        "rect(1px, 2px, 3px, 4px)",
        "rect(1px 2px 3px)",
        "xywh(1px 2px -3px 4px)",
        "xywh(1px 2px 3px)",
        "polygon()",
        "path('')",
        "path('M0 0 bogus')",
        "circle(10px) fill-box stroke-box",
        "circle(10px),",
        "circle(10)",
        "circle(calc(10))",
        "circle(calc(1deg))",
        "circle(calc(1px + ))",
        "inset(calc(0))",
        "",
        "none",
        "url(#a)",
    ];
    for v in invalid {
        assert!(read(v).is_none(), "{v}");
    }
    // Chrome は有効だが、まだ描かない（読まない）形
    for v in ["polygon(round 2px, 0 0, 10px 0, 10px 10px)", "shape(from 0 0, line to 10px 10px)"] {
        assert!(read(v).is_none(), "{v}");
    }
}

/// 読んだ部品：箱・既定の位置・向かいの辺・角の丸み・位置の端。
#[test]
fn shape_parts() {
    let s = read("inset(1px 2px 3px) fill-box").unwrap();
    assert_eq!((s.kind, s.reference), (SHAPE_INSET, BOX_FILL));
    let px = |v: f64| Lp::len_of(Length::new(v, Unit::Px));
    assert_eq!(s.v, [px(1.0), px(2.0), px(3.0), px(2.0)]);
    assert_eq!(read("view-box").unwrap().reference, BOX_VIEW);
    assert_eq!(read("circle()").unwrap().reference, BOX_STROKE);
    let c = read("circle()").unwrap();
    assert_eq!((c.v[0].kind, c.at), (LP_CLOSEST, [Lp::percent(50.0), Lp::percent(50.0)]));
    let c = read("circle(at right 5px top)").unwrap_or(Shape::EMPTY);
    assert_eq!(c.kind, SHAPE_BOX, "3 つの値の位置は読まない");
    let c = read("circle(at right 5px bottom 4px)").unwrap();
    assert_eq!((c.at[0].end, c.at[0].len.value, c.at[1].end, c.at[1].len.value), (1, 5.0, 1, 4.0));
    let c = read("circle(at bottom left)").unwrap();
    assert_eq!((c.at[0].end, c.at[1].end), (0, 1));
    let r = read("inset(0 round 1px 2px / 3px)").unwrap();
    let l = |v: f64| Length::new(v, Unit::Px);
    assert_eq!(r.radii, [l(1.0), l(2.0), l(1.0), l(2.0), l(3.0), l(3.0), l(3.0), l(3.0)]);
    let p = read("polygon(evenodd, 0 0, 10px 0, 10px 10px)").unwrap();
    assert_eq!(p.evenodd, 1);
    let src = "polygon(evenodd, 0 0, 10px 0, 10px 10px)";
    assert_eq!(p.list.of(src.as_bytes()), b"0 0, 10px 0, 10px 10px");
}
