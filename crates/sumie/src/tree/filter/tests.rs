#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::indexing_slicing,
    clippy::float_cmp,
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation
)]

use super::*;
use crate::budget::Budget;
use crate::cancel::Never;
use crate::error::Stage;
use crate::style::ParseOptions;

fn svg(body: &str) -> String {
    format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"100\" height=\"100\">{body}</svg>")
}

/// 型紙とプリミティブの写し。
struct Got {
    defs: Vec<FilterDef>,
    prims: Vec<Prim>,
    inputs: Vec<u32>,
    nums: Vec<f64>,
    /// 型紙ごとの filter の要素の id
    ids: Vec<String>,
}

impl Got {
    fn def(&self, id: &str) -> &FilterDef {
        let i = self.ids.iter().position(|x| x == id).unwrap_or_else(|| panic!("{id} がない: {:?}", self.ids));
        &self.defs[i]
    }

    fn prims(&self, id: &str) -> Vec<Prim> {
        let d = self.def(id);
        self.prims[d.prims[0] as usize..(d.prims[0] + d.prims[1]) as usize].to_vec()
    }

    fn kinds(&self, id: &str) -> Vec<u8> {
        self.prims(id).iter().map(|p| p.kind).collect()
    }

    fn inputs(&self, p: &Prim) -> Vec<u32> {
        self.inputs[p.inputs[0] as usize..(p.inputs[0] + p.inputs[1]) as usize].to_vec()
    }

    fn nums(&self, p: &Prim) -> Vec<f64> {
        self.nums[p.nums[0] as usize..(p.nums[0] + p.nums[1]) as usize].to_vec()
    }
}

fn gathered(body: &str) -> Got {
    let src = svg(body);
    let d = crate::doc::parse(src.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
    let b = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let images = crate::tree::image::decode_all(&d, None, &b).unwrap();
    let set = gather(&d, &images, &b).unwrap();
    assert_eq!(set.elements, set.defs.len());
    let ids = set
        .defs
        .as_slice()
        .iter()
        .map(|x| {
            let n = d.xml.node(x.node).unwrap();
            String::from_utf8(d.xml.attr(d.input, n, NS_NONE, b"id", &b).unwrap().unwrap_or(b"").to_vec()).unwrap()
        })
        .collect();
    Got {
        defs: set.defs.as_slice().to_vec(),
        prims: set.prims.as_slice().to_vec(),
        inputs: set.inputs.as_slice().to_vec(),
        nums: set.nums.as_slice().to_vec(),
        ids,
    }
}

const R: &str = "<rect width=\"10\" height=\"10\" filter=\"url(#f)\"/>";

/// 参照される filter だけを型紙にする（参照がなければ何も作らない）。
#[test]
fn only_referenced_filters() {
    let g = gathered("<filter id=\"f\"><feFlood/></filter><filter id=\"g\"><feFlood/></filter>");
    assert!(g.defs.is_empty());
    let g = gathered(&format!("<filter id=\"f\"><feFlood/></filter><filter id=\"g\"><feFlood/></filter>{R}"));
    assert_eq!(g.ids, ["f"]);
    // 並びの中の url も（引けない url・filter でない要素は印を付けない）
    let g = gathered(
        "<filter id=\"f\"><feFlood/></filter><filter id=\"g\"><feFlood/></filter><rect id=\"r\"/>\
         <rect filter=\"url(#none) url(#r) url(#g) invert(1)\"/>",
    );
    assert_eq!(g.ids, ["g"]);
}

/// 領域と単位（既定は objectBoundingBox の -10%・120%。% は割合と印で、既定の値も % で書いたものとして扱う）。
#[test]
fn region_and_units() {
    let g = gathered(&format!("<filter id=\"f\"><feFlood/></filter>{R}"));
    let d = g.def("f");
    assert_eq!((d.units, d.prim_units, d.pct, d.kind), (UNITS_OBB, UNITS_USER, 0b1111, FILTER_ELEMENT));
    assert_eq!(d.region, [-0.1, -0.1, 1.2, 1.2]);
    let g = gathered(&format!(
        "<filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"10\" width=\"50%\" style=\"font-size: 20px\" \
         height=\"2em\"><feFlood/></filter>{R}"
    ));
    let d = g.def("f");
    assert_eq!(d.units, UNITS_USER);
    assert_eq!(d.region, [10.0, -0.1, 0.5, 40.0]);
    assert_eq!(d.pct, 0b0110);
    // objectBoundingBox でも % は割合と印、ほかはユーザー単位の数。壊れた値・ちょうどでない単位の言葉は既定
    let g = gathered(&format!(
        "<filter id=\"f\" filterUnits=\" userSpaceOnUse\" x=\"10%\" y=\"0.5\" width=\"abc\" primitiveUnits=\"objectBoundingBox\">\
         <feFlood/></filter>{R}"
    ));
    let d = g.def("f");
    assert_eq!((d.units, d.prim_units, d.pct), (UNITS_OBB, UNITS_OBB, 0b1101));
    assert_eq!(d.region, [0.1, 0.5, 1.2, 1.2]);
}

/// 様式のない filter（display: none・止める要素の中）の feFlood は飛ばし、ほかは残す。色の空間は箱がなければ属性か sRGB。
#[test]
fn styled_and_layout() {
    let flood = "<feFlood flood-color=\"lime\"/><feOffset/>";
    // 描かない入れ物の中：様式と箱がある
    let g = gathered(&format!("<defs><filter id=\"f\">{flood}</filter></defs>{R}"));
    let p = g.prims("f");
    assert_eq!(g.kinds("f"), [P_FLOOD, P_OFFSET]);
    assert_eq!(p[0].color, [0.0, 255.0, 0.0, 1.0]);
    assert_eq!((p[0].linear, p[1].linear), (1, 1));
    // display: none の filter：様式がない（feFlood を飛ばす）。色の空間は sRGB
    let g = gathered(&format!("<filter id=\"f\" display=\"none\">{flood}</filter>{R}"));
    assert_eq!(g.kinds("f"), [P_OFFSET]);
    assert_eq!(g.prims("f")[0].linear, 0);
    // display: none の g の中：様式と箱がある
    let g = gathered(&format!("<g display=\"none\"><filter id=\"f\">{flood}</filter></g>{R}"));
    assert_eq!(g.kinds("f"), [P_FLOOD, P_OFFSET]);
    assert_eq!(g.prims("f")[0].linear, 1);
    // display: none の svg・偽の条件の g・止める要素（desc・知らない要素・SVG でない要素・use）の中：様式がない
    for wrap in [
        "<svg display=\"none\">{}</svg>",
        "<g systemLanguage=\"xx-unknown\">{}</g>",
        "<desc>{}</desc>",
        "<foo>{}</foo>",
        "<x:a xmlns:x=\"urn:x\">{}</x:a>",
        "<use>{}</use>",
        "<g style=\"content-visibility: hidden\">{}</g>",
    ] {
        let g = gathered(&format!("{}{R}", wrap.replace("{}", &format!("<filter id=\"f\">{flood}</filter>"))));
        assert_eq!(g.kinds("f"), [P_OFFSET], "{wrap}");
        assert_eq!(g.prims("f")[0].linear, 0, "{wrap}");
    }
    // 図形・文字の中：様式はあるが箱がない（色の空間は属性か sRGB）
    for wrap in ["<rect>{}</rect>", "<text>{}</text>", "<linearGradient>{}</linearGradient>"] {
        let g = gathered(&format!("{}{R}", wrap.replace("{}", &format!("<filter id=\"f\">{flood}</filter>"))));
        assert_eq!(g.kinds("f"), [P_FLOOD, P_OFFSET], "{wrap}");
        assert_eq!(g.prims("f")[0].linear, 0, "{wrap}");
        let g = gathered(&format!(
            "{}{R}",
            wrap.replace(
                "{}",
                &format!("<filter id=\"f\" color-interpolation-filters=\" LinearRGB \">{flood}</filter>")
            )
        ));
        assert_eq!(g.prims("f")[0].linear, 1, "{wrap}");
    }
    // 選ばれない switch の子：様式はあるが箱がない
    let g = gathered(&format!("<switch><g/><g><filter id=\"f\">{flood}</filter></g></switch>{R}"));
    assert_eq!(g.kinds("f"), [P_FLOOD, P_OFFSET]);
    assert_eq!(g.prims("f")[0].linear, 0);
    // filter 自身の条件は照らさない
    let g = gathered(&format!("<filter id=\"f\" systemLanguage=\"xx-unknown\">{flood}</filter>{R}"));
    assert_eq!(g.kinds("f"), [P_FLOOD, P_OFFSET]);
}

/// プリミティブの display: none・contents は様式と箱を持たない（色の空間は属性か filter の値）。
#[test]
fn primitive_display() {
    let g = gathered(&format!(
        "<filter id=\"f\" style=\"color-interpolation-filters: sRGB\">\
           <feFlood display=\"none\"/><feFlood style=\"display: contents\"/>\
           <feOffset display=\"none\"/><feOffset display=\"none\" color-interpolation-filters=\"linearRGB\"/>\
           <feOffset/><feFlood visibility=\"hidden\" systemLanguage=\"xx-unknown\"/>\
         </filter>{R}"
    ));
    let p = g.prims("f");
    assert_eq!(g.kinds("f"), [P_OFFSET, P_OFFSET, P_OFFSET, P_FLOOD]);
    // 箱のない filter の値は、filter の箱で計算した値（sRGB）
    assert_eq!(p.iter().map(|p| p.linear).collect::<Vec<_>>(), [0, 1, 0, 0]);
    // 知らないプリミティブ・文字・SVG でない要素・入れ子の要素は飛ばす
    let g = gathered(&format!(
        "<filter id=\"f\">text<feFoo/><x:feFlood xmlns:x=\"urn:x\"/><g><feFlood/></g><feTile/></filter>{R}"
    ));
    assert_eq!(g.kinds("f"), [P_TILE]);
    let g = gathered(&format!("<filter id=\"f\"><feFoo/></filter>{R}"));
    assert_eq!(g.def("f").prims[1], 0);
}

/// 入力の名前（組み込みの名前を先に、前で最も近い result、なければ既定）。
#[test]
fn inputs_resolve() {
    let g = gathered(&format!(
        "<filter id=\"f\">\
           <feFlood result=\"a\"/>\
           <feOffset in=\"a\" result=\"a\"/>\
           <feOffset in=\"a\"/>\
           <feOffset in=\"SourceAlpha\" result=\"SourceGraphic\"/>\
           <feOffset in=\"SourceGraphic\"/>\
           <feBlend in=\"zz\" in2=\"later\"/>\
           <feOffset in=\"self\" result=\"self\"/>\
           <feOffset in=\"FillPaint\"/>\
           <feOffset in=\" a\" result=\"later\"/>\
           <feComposite in=\"\"/>\
           <feFlood display=\"none\" result=\"skipped\"/>\
           <feOffset in=\"skipped\"/>\
         </filter>{R}"
    ));
    let p = g.prims("f");
    let ins: Vec<Vec<u32>> = p.iter().map(|p| g.inputs(p)).collect();
    assert_eq!(
        ins,
        [
            vec![],
            vec![0],
            vec![1],
            vec![IN_SOURCE_ALPHA],
            vec![IN_SOURCE_GRAPHIC],
            vec![4, 4],
            vec![5],
            vec![6],
            vec![7],
            vec![8, 8],
            vec![9],
        ]
    );
    // 初めのプリミティブの既定は SourceGraphic
    let g = gathered(&format!(
        "<filter id=\"f\"><feOffset/><feMerge><feMergeNode/><feMergeNode in=\"SourceAlpha\"/>\
         <x:feMergeNode xmlns:x=\"urn:x\"/><feMergeNode display=\"none\" in=\"none\"/></feMerge><feMerge/></filter>{R}"
    ));
    let p = g.prims("f");
    assert_eq!(g.inputs(&p[0]), [IN_SOURCE_GRAPHIC]);
    assert_eq!(g.inputs(&p[1]), [0, IN_SOURCE_ALPHA, 0]);
    assert!(g.inputs(&p[2]).is_empty());
}

/// 数の属性（書いた印・壊れた印と既定の値）と言葉の属性。
#[test]
fn numbers_and_words() {
    let g = gathered(&format!(
        "<filter id=\"f\">\
           <feGaussianBlur stdDeviation=\"1 2\"/>\
           <feGaussianBlur stdDeviation=\"3\"/>\
           <feGaussianBlur stdDeviation=\"1px\"/>\
           <feDropShadow dx=\"5\"/>\
           <feColorMatrix type=\"saturate\" values=\"0.5\"/>\
           <feColorMatrix type=\"Saturate\" values=\"1 2,\"/>\
           <feColorMatrix values=\"1 x\"/>\
           <feConvolveMatrix order=\"3.9 2.1\" kernelMatrix=\"1 2 3 4 5 6\" edgeMode=\"wrap\" preserveAlpha=\"true\"/>\
           <feTurbulence numOctaves=\"2.5\" type=\"fractalNoise\" stitchTiles=\"stitch\"/>\
           <feDisplacementMap xChannelSelector=\"R\" yChannelSelector=\"g\"/>\
         </filter>{R}"
    ));
    let p = g.prims("f");
    assert_eq!(g.nums(&p[0]), [1.0, 2.0]);
    assert_eq!((p[0].set, p[0].bad), (1, 0));
    assert_eq!(g.nums(&p[1]), [3.0, 3.0]);
    assert_eq!(g.nums(&p[2]), [0.0, 0.0]);
    assert_eq!((p[2].set, p[2].bad), (1, 1));
    assert_eq!(g.nums(&p[3]), [5.0, 2.0, 2.0, 2.0]);
    assert_eq!(p[3].set, 1);
    assert_eq!(p[4].modes[0], MATRIX_SATURATE);
    assert_eq!(g.nums(&p[4]), [1.0, 0.5]);
    assert_eq!(p[5].modes[0], MATRIX_MATRIX);
    assert_eq!(g.nums(&p[5]), [2.0, 1.0, 2.0]);
    assert_eq!(g.nums(&p[6]), [0.0]);
    assert_eq!(p[6].bad, 1);
    assert_eq!(g.nums(&p[7]), [3.0, 2.0, 0.0, 0.0, 0.0, 0.0, 6.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
    assert_eq!(p[7].set, 1 | 1 << 6);
    assert_eq!(p[7].modes[..2], [1, 1]);
    assert_eq!(g.nums(&p[8]), [0.0, 0.0, 1.0, 0.0]);
    assert_eq!(p[8].bad, 1 << 2);
    assert_eq!(p[8].modes[..2], [1, 1]);
    assert_eq!(p[9].modes[..2], [0, 3]);
}

/// 転送の関数（チャンネルごとに最後のもの）と光源（初めのもの）と部分領域。
#[test]
fn children_and_subregion() {
    let g = gathered(&format!(
        "<filter id=\"f\" primitiveUnits=\"userSpaceOnUse\">\
           <feComponentTransfer x=\"10%\" y=\"5\" width=\"bad\" height=\"\">\
             <feFuncR type=\"table\" tableValues=\"0 1\"/>\
             <feFuncR type=\"linear\" slope=\"2\"/>\
             <feFuncA type=\"discrete\" tableValues=\"1 0.5 0\"/>\
             <feFuncB display=\"none\" type=\"gamma\" exponent=\"3\"/>\
           </feComponentTransfer>\
           <feDiffuseLighting lighting-color=\"red\" surfaceScale=\"2\">\
             <feFoo/><fePointLight x=\"1\" y=\"2\" z=\"3\"/><feDistantLight azimuth=\"9\"/>\
           </feDiffuseLighting>\
           <feSpecularLighting x=\"10 20\" y=\"5foo\"/>\
         </filter>{R}"
    ));
    let p = g.prims("f");
    assert_eq!(p[0].modes, [FUNC_LINEAR, FUNC_IDENTITY, FUNC_GAMMA, FUNC_DISCRETE]);
    let n = g.nums(&p[0]);
    assert_eq!(n.len(), 24 + 3);
    assert_eq!(n[..6], [2.0, 0.0, 1.0, 1.0, 0.0, 0.0]);
    assert_eq!(n[12..18], [1.0, 0.0, 1.0, 3.0, 0.0, 0.0]);
    assert_eq!(n[18..24], [1.0, 0.0, 1.0, 1.0, 0.0, 3.0]);
    assert_eq!(n[24..], [1.0, 0.5, 0.0]);
    // 壊れた値は、書いた 0（x・y）と 100%（幅・高さ）
    assert_eq!((p[0].sub_set, p[0].sub_pct), (0b1111, 0b1101));
    assert_eq!(p[0].sub, [0.1, 5.0, 1.0, 1.0]);
    assert_eq!((p[2].sub_set, p[2].sub_pct, p[2].sub), (0b0011, 0b0011, [0.0; 4]));
    assert_eq!(p[1].modes[0], LIGHT_POINT);
    assert_eq!(p[1].color, [255.0, 0.0, 0.0, 1.0]);
    let n = g.nums(&p[1]);
    assert_eq!(n[..3], [2.0, 1.0, 0.0]);
    assert_eq!(n[5..8], [1.0, 2.0, 3.0]);
    assert_eq!(n[11], 1.0);
    assert_eq!(p[2].modes[0], LIGHT_NONE);
    assert_eq!(p[2].color, [255.0, 255.0, 255.0, 1.0]);
}

/// 外接矩形の幅か高さが 0 の要素（横線・縦線・点）も、箱の位置と 0 でない側の大きさは使い、filter の領域だけは解けない。箱のない要素
/// （空の群）と裏返った箱は、位置も大きさも 0。
#[test]
fn flat_boxes_keep_their_place() {
    let new = |x0, y0, x1, y1| Units::new(crate::geom::Rect { x0, y0, x1, y1 }, [100.0, 50.0], true);
    let inf = f64::INFINITY;
    let cases = [
        (new(10.0, 20.0, 40.0, 60.0), [10.0, 20.0, 30.0, 40.0], true),
        (new(10.0, 20.0, 40.0, 20.0), [10.0, 20.0, 30.0, 0.0], false),
        (new(10.0, 20.0, 10.0, 60.0), [10.0, 20.0, 0.0, 40.0], false),
        (new(10.0, 20.0, 10.0, 20.0), [10.0, 20.0, 0.0, 0.0], false),
        (new(40.0, 20.0, 10.0, 60.0), [0.0; 4], false),
        (new(inf, inf, -inf, -inf), [0.0; 4], false),
        (new(-inf, 0.0, inf, 1.0), [0.0; 4], false),
    ];
    let g = gathered(
        "<filter id=\"f\"/><filter id=\"u\" filterUnits=\"userSpaceOnUse\"/>\
         <rect width=\"9\" height=\"9\" filter=\"url(#f) url(#u)\"/>",
    );
    for (u, want, ok) in cases {
        assert_eq!(u.frame(UNITS_OBB), want);
        assert_eq!(u.region(g.def("f")).is_some(), ok);
        assert!(u.region(g.def("u")).is_some());
    }
}

/// 結果の空間は最後のプリミティブの空間。feFlood と feImage で終われば、書いた空間に依らず sRGB（続く CSS の関数の空間になる）。
#[test]
fn image_and_flood_results_are_srgb() {
    for (body, want) in [
        ("<feImage href=\"#x\"/>", 0),
        ("<feOffset/><feImage href=\"#x\"/>", 0),
        ("<feFlood/>", 0),
        ("<feImage href=\"#x\"/><feOffset/>", 1),
        ("<feImage href=\"#x\"/><feMerge><feMergeNode/></feMerge>", 1),
        ("<feTurbulence/>", 1),
        ("<feOffset/>", 1),
        ("<feOffset color-interpolation-filters=\"sRGB\"/>", 0),
        ("", 0),
    ] {
        let g = gathered(&format!("<g id=\"x\"/><filter id=\"f\">{body}</filter>{R}"));
        assert_eq!(result_space(g.def("f"), &g.prims), want, "{body}");
    }
}

/// flood の色（flood-opacity を掛け、currentColor はプリミティブの color）。
#[test]
fn flood_colors() {
    let g = gathered(&format!(
        "<filter id=\"f\" style=\"color: blue\">\
           <feFlood flood-color=\"currentColor\" flood-opacity=\"0.5\"/>\
           <feFlood style=\"color: red; flood-color: currentColor\"/>\
           <feDropShadow flood-color=\"#00ff0080\"/>\
         </filter>{R}"
    ));
    let p = g.prims("f");
    assert_eq!(p[0].color, [0.0, 0.0, 255.0, 0.5]);
    assert_eq!(p[1].color, [255.0, 0.0, 0.0, 1.0]);
    assert_eq!(p[2].color[..3], [0.0, 255.0, 0.0]);
    assert!((p[2].color[3] - 128.0 / 255.0).abs() < 1e-6);
}

/// CSS の関数のプリミティブ（Filter Effects 1 §13 の式。sRGB）。
#[test]
fn css_functions() {
    let b = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let mut set = FilterSet::new(&b);
    let base = Base {
        default_font: 16.0,
        root_font: 16.0,
        root_line: 18.4,
        viewport: Some((100.0, 100.0)),
        doc: Some((100.0, 100.0)),
        outermost: false,
        content_sized: false,
    };
    let def = start_css(&mut set, &b).unwrap();
    let red = Color { r: 255.0, g: 0.0, b: 0.0, a: 1.0 };
    let fns = [
        FilterFn::Blur(Length::new(2.0, Unit::Em)),
        FilterFn::Amount(Amount::Invert, 0.25),
        FilterFn::Amount(Amount::Opacity, 0.5),
        FilterFn::Amount(Amount::Contrast, 2.0),
        FilterFn::Amount(Amount::Grayscale, 1.0),
        FilterFn::HueRotate(90.0),
        FilterFn::DropShadow {
            color: None,
            dx: Length::new(1.0, Unit::Px),
            dy: Length::new(1e300, Unit::Px),
            std: Length::new(3.0, Unit::None),
        },
    ];
    for f in &fns {
        push_css(&mut set, def, f, red, (10.0, 12.0), &base, &b).unwrap();
    }
    let d = set.defs.as_slice()[def as usize];
    assert_eq!((d.kind, d.node, d.prims), (FILTER_CSS, NONE, [0, 7]));
    let p = set.prims.as_slice();
    let nums = |p: &Prim| set.nums.as_slice()[p.nums[0] as usize..(p.nums[0] + p.nums[1]) as usize].to_vec();
    let ins = |p: &Prim| set.inputs.as_slice()[p.inputs[0] as usize..(p.inputs[0] + p.inputs[1]) as usize].to_vec();
    assert_eq!(
        p.iter().map(|p| p.kind).collect::<Vec<_>>(),
        [P_BLUR, P_COLOR_MATRIX, P_COLOR_MATRIX, P_COLOR_MATRIX, P_COLOR_MATRIX, P_COLOR_MATRIX, P_DROP_SHADOW]
    );
    assert!(p.iter().all(|p| p.linear == 0));
    // 関数 1 つの数は見積もりの上限まで（行列の関数で上限ちょうど）
    assert!(p.iter().all(|p| u64::from(p.nums[1]) <= crate::doc::weights::CSS_NUMS_MAX));
    assert_eq!(u64::from(p[1].nums[1]), crate::doc::weights::CSS_NUMS_MAX);
    assert_eq!(ins(&p[0]), [IN_SOURCE_GRAPHIC]);
    assert_eq!(ins(&p[3]), [2]);
    assert_eq!(nums(&p[0]), [20.0, 20.0]);
    // 行列の関数は 20 の値（f32 の係数。ADR-207）
    let mat = |p: &Prim| {
        assert_eq!(p.modes[0], MATRIX_MATRIX);
        let n = nums(p);
        assert_eq!(n[0], 20.0);
        n[1..].to_vec()
    };
    let id = |i: usize| if i.is_multiple_of(6) { 1.0 } else { 0.0 };
    // invert(0.25)：対角 1 − 2a、足す項 a
    let m = mat(&p[1]);
    for (i, &v) in m.iter().enumerate() {
        let want = match i {
            0 | 6 | 12 => 0.5,
            4 | 9 | 14 => 0.25,
            _ => id(i),
        };
        assert_eq!(v, want, "{i}");
    }
    // opacity(0.5)：α の行
    let m = mat(&p[2]);
    for (i, &v) in m.iter().enumerate() {
        assert_eq!(v, if i == 18 { 0.5 } else { id(i) }, "{i}");
    }
    // contrast(2)：対角 a、足す項 0.5 − 0.5a
    let m = mat(&p[3]);
    for (i, &v) in m.iter().enumerate() {
        let want = match i {
            0 | 6 | 12 => 2.0,
            4 | 9 | 14 => -0.5,
            _ => id(i),
        };
        assert_eq!(v, want, "{i}");
    }
    // grayscale(1)：輝度の行（f32 の係数）
    let m = mat(&p[4]);
    assert_eq!(m[..3], [f64::from(0.2126f32), f64::from(0.7152f32), f64::from(0.0722f32)]);
    assert_eq!((p[5].modes[0], nums(&p[5])), (MATRIX_HUE_ROTATE, vec![1.0, 90.0]));
    // drop-shadow：currentColor は使う要素の color、長さは ±2²⁵ で切る
    assert_eq!(p[6].color, [255.0, 0.0, 0.0, 1.0]);
    assert_eq!(nums(&p[6]), [1.0, CSS_LEN_MAX, 3.0, 3.0]);
}

/// CSS の関数ごとの数の欄の数は、見積もりの名前ごとの上限（`doc::weights::css_fn_nums`）と同じ（3 回目のレビュー）。
#[test]
fn css_function_nums_match_estimate() {
    use crate::doc::weights::css_fn_nums;
    let b = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let mut set = FilterSet::new(&b);
    let base = Base {
        default_font: 16.0,
        root_font: 16.0,
        root_line: 18.4,
        viewport: Some((100.0, 100.0)),
        doc: Some((100.0, 100.0)),
        outermost: false,
        content_sized: false,
    };
    let def = start_css(&mut set, &b).unwrap();
    let px = Length::new(1.0, Unit::Px);
    let shadow = FilterFn::DropShadow { color: None, dx: px, dy: px, std: px };
    let cases: [(&[u8], FilterFn); 10] = [
        (b"blur", FilterFn::Blur(px)),
        (b"hue-rotate", FilterFn::HueRotate(10.0)),
        (b"drop-shadow", shadow),
        (b"saturate", FilterFn::Amount(Amount::Saturate, 0.5)),
        (b"grayscale", FilterFn::Amount(Amount::Grayscale, 0.5)),
        (b"sepia", FilterFn::Amount(Amount::Sepia, 0.5)),
        (b"brightness", FilterFn::Amount(Amount::Brightness, 0.5)),
        (b"contrast", FilterFn::Amount(Amount::Contrast, 0.5)),
        (b"invert", FilterFn::Amount(Amount::Invert, 0.5)),
        (b"opacity", FilterFn::Amount(Amount::Opacity, 0.5)),
    ];
    let red = Color { r: 255.0, g: 0.0, b: 0.0, a: 1.0 };
    for (name, f) in &cases {
        let before = set.prims.len();
        push_css(&mut set, def, f, red, (10.0, 12.0), &base, &b).unwrap();
        let p = set.prims.as_slice()[before];
        let want = css_fn_nums(name);
        assert!(u64::from(p.nums[1]) <= want, "{}", String::from_utf8_lossy(name));
        assert!(want <= crate::doc::weights::CSS_NUMS_MAX);
        assert_eq!(css_fn_nums(&name.to_ascii_uppercase()), want);
    }
    assert_eq!(css_fn_nums(b"url"), 0);
    assert_eq!(css_fn_nums(b"rgba"), 0);
    // 読む関数の名前はどれも上の表にあり、数の欄の上限が 0 でない（関数が増えたら見積もりも増やす。4 回目のレビュー）
    for name in crate::values::filter::FUNCTIONS {
        assert!(cases.iter().any(|(n, _)| n == name), "{}", String::from_utf8_lossy(name));
        assert!(css_fn_nums(name) > 0);
    }
    // 宣言の値ごとの項と数の欄の上限（`(` の数と名前。escape と長い値はバイト数から）
    let shape = |v: &str| crate::doc::weights::filter_shape(v.as_bytes(), &b).unwrap();
    assert_eq!(shape("drop-shadow(0 1px 2px rgba(0,0,0,.3))"), (2, 4));
    assert_eq!(shape("url(#a) Blur(1px)"), (2, 2));
    assert_eq!(shape("invert(1)invert()"), (2, 42));
    assert_eq!(shape("sepia()sepia()"), (2, 42));
    assert_eq!(shape("url(\"blur(\")"), (2, 2));
    assert_eq!(shape("none"), (0, 0));
    let esc = "bl\\75 r(1px)";
    assert_eq!(shape(esc), (1, (esc.len() as u64 / 7 + 1) * 21));
    let long = "blur(1px) ".repeat(30);
    assert_eq!(shape(&long), (long.len() as u64 / 4 + 1, (long.len() as u64 / 7 + 1) * 21));
    // いちばん詰まった長い値：間のない sepia() と、最後の閉じない sepia(（バイト数からの上限が足りる）
    let dense = format!("{}sepia(", "sepia()".repeat(39));
    assert!(dense.len() > crate::doc::weights::FILTER_SCAN_MAX);
    assert!(shape(&dense).1 >= 40 * 21);
}

/// 種つきの変異：読めた filter の値の項の数と、CSS の関数が積む数の欄の数は、見積もりの宣言ごとの上限
/// （`doc::weights::filter_shape`）以下（escape・注釈・大文字・url の中の括弧・閉じない関数・長い値。4 回目のレビュー）。
#[test]
fn filter_shape_bounds_mutated_values() {
    use crate::values::filter::{FilterCx, filter_list};
    let seeds = [
        "blur(2px) drop-shadow(red 1px 2px 3px) url(#a) hue-rotate(1turn)",
        "grayscale(50%) invert(1) opacity(0.5) sepia(2) saturate(3) contrast(2) brightness(150%)",
        "drop-shadow(calc(1px + 2px) min(1px, 2px)) blur(calc(1px * 2))invert(calc(50%))sepia(abs(-1))",
        "drop-shadow(rgb(1 2 3 / 50%) 1e3px -2em 0) url(\"x(y\") INVERT() Sepia(",
        "\\69 nvert(1) in\\76 ert() /**/opacity(0) url( a(b )",
    ];
    let dict: &[&[u8]] = &[
        b"blur(",
        b"BLUR(",
        b"drop-shadow(",
        b"hue-rotate(",
        b"invert(",
        b"inv\\65rt(",
        b"\\69 nvert(",
        b"grayscale(",
        b"sepia(",
        b"opacity(",
        b"brightness(",
        b"contrast(",
        b"saturate(",
        b"url(",
        b"url(\"(\")",
        b"rgba(",
        b"calc(",
        b"min(",
        b"+",
        b")",
        b"(",
        b",",
        b"1",
        b"px",
        b"%",
        b" ",
        b"\\",
        b"\"",
        b"/**/",
        b"\xc3\xa9",
    ];
    let b = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let base = Base {
        default_font: 16.0,
        root_font: 16.0,
        root_line: 18.4,
        viewport: Some((100.0, 100.0)),
        doc: Some((100.0, 100.0)),
        outermost: false,
        content_sized: false,
    };
    let red = Color { r: 255.0, g: 0.0, b: 0.0, a: 1.0 };
    let mut read = 0;
    for v in sumie_testkit::mutate::cases(0x5EED_5A9E, 40_000, &seeds.map(str::as_bytes), dict, 512) {
        let shape = crate::doc::weights::filter_shape(&v, &b).unwrap();
        for attr in [false, true] {
            let mut set = FilterSet::new(&b);
            let def = start_css(&mut set, &b).unwrap();
            let mut fns = Vec::new();
            let cx = FilterCx { attr, viewport: true };
            let n = filter_list(
                &v,
                crate::xml::lex::Span::new(0, v.len()),
                cx,
                crate::values::MathAt::shape(true, false),
                &b,
                &mut |f| {
                    fns.push(f);
                    Ok(())
                },
            )
            .unwrap();
            let Some(n) = n else { continue };
            read += 1;
            for f in &fns {
                push_css(&mut set, def, f, red, (10.0, 12.0), &base, &b).unwrap();
            }
            let text = String::from_utf8_lossy(&v);
            assert!(n as u64 <= shape.0, "項：{text}");
            assert!(set.nums.len() as u64 <= shape.1, "数の欄：{text}");
        }
    }
    assert!(read > 1000, "{read}");
}

/// 型の大きさ（見積もりの数と照らす）。
#[test]
fn sizes() {
    use crate::doc::weights::{FILTER_DEF_BYTES, FILTER_FRAME_BYTES, FILTER_LOOK_BYTES, PRIM_BYTES};
    assert_eq!(size_of::<FilterDef>() as u64, FILTER_DEF_BYTES);
    assert_eq!(size_of::<Prim>() as u64, PRIM_BYTES);
    assert_eq!(size_of::<Look>() as u64, FILTER_LOOK_BYTES);
    assert_eq!(size_of::<Frame>() as u64, FILTER_FRAME_BYTES);
}
