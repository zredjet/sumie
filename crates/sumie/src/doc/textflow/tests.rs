#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::indexing_slicing,
    clippy::unwrap_used
)]

use super::*;
use crate::budget::CANCEL_INTERVAL;
use crate::cancel::Never;
use crate::doc::walk::walk_build_text;
use crate::error::Stage;
use crate::style::ParseOptions;
use crate::style::text_values::{ANCHOR_END, KERN_NONE, SLANT_ITALIC, SLANT_OBLIQUE};

/// `text` 1 つの中身（要素は（値・箱のある親の塗り）つき）。
#[derive(Debug, Clone)]
struct Flow {
    text: String,
    /// 字ごとの要素の番号
    owner: Vec<u32>,
    /// 文字の節の頭
    first: Vec<bool>,
    elems: Vec<FlowElem>,
    values: Vec<TextValues>,
    styles: Vec<Computed>,
    nums: Vec<f64>,
    later: Option<Later>,
    unsure: bool,
    lang: Vec<String>,
}

impl Flow {
    fn v(&self, e: usize) -> &TextValues {
        &self.values[self.elems[e].values as usize]
    }

    fn list(&self, r: NumRange) -> &[f64] {
        &self.nums[r.from as usize..r.to as usize]
    }
}

fn flows(svg: &str) -> Vec<Flow> {
    let d = crate::doc::parse(svg.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
    let b = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let ids = FlowIds::new();
    let start = core::cell::Cell::new(None);
    let mut out = Vec::new();
    walk_build_text(&d, d.refs.wants.as_slice(), &[], &b, &start, &mut |item| {
        let Some(s) = start.take() else { return Ok(()) };
        let t = text_flow(&d, item, &s, &ids, &b)?;
        let mut lang = Vec::new();
        for e in t.elems.as_slice() {
            let v = t.values.get(e.values as usize).unwrap();
            lang.push(String::from_utf8(v.lang(&d.xml, d.input, &b)?.to_vec()).unwrap());
        }
        out.push(Flow {
            text: t.chars.as_slice().iter().map(|c| c.c).collect(),
            owner: t.chars.as_slice().iter().map(|c| c.elem).collect(),
            first: t.chars.as_slice().iter().map(|c| c.first != 0).collect(),
            elems: t.elems.as_slice().to_vec(),
            values: t.values.as_slice().to_vec(),
            styles: t.styles.as_slice().to_vec(),
            nums: t.nums.as_slice().to_vec(),
            later: t.later.map(|l| l.0),
            unsure: t.unsure,
            lang,
        });
        Ok(())
    })
    .unwrap();
    assert!(b.max_spend() < CANCEL_INTERVAL && !b.over_released());
    out
}

/// 200×100・文字の大きさ 20 の文書に置く。
fn doc(body: &str) -> Vec<Flow> {
    flows(&format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100" font-size="20">{body}</svg>"#))
}

fn one(body: &str) -> Flow {
    let mut all = doc(body);
    assert_eq!(all.len(), 1, "{body}");
    all.pop().unwrap()
}

/// 中身だけの `text` の字。
fn text(body: &str) -> String {
    one(&format!("<text>{body}</text>")).text
}

/// `<p>` を空白を残す tspan に読み替える。
fn pre(body: &str) -> String {
    text(&body.replace("<p>", r#"<tspan style="white-space:pre">"#).replace("</p>", "</tspan>"))
}

/// 空白のまとめ（字の並びは Chrome 159 の DOM の字の数と照らした）。
#[test]
fn white_space_collapses_across_elements() {
    for (body, want) in [
        ("  a  b  ", "a b"),
        ("a\n\t b&#13;", "a b"),
        ("a <tspan> b</tspan>", "a b"),
        ("a<tspan> </tspan> <tspan> b </tspan> ", "a b"),
        ("a <!-- x --> b", "a b"),
        ("a <tspan/> b", "a b"),
        ("a <title> t </title> b", "a b"),
        ("a <g>x</g> b", "a b"),
        ("a <tspan display='none'>x</tspan> b", "a b"),
        ("a<![CDATA[  ]]>b", "a b"),
        ("\u{a0} a\u{a0}", "\u{a0} a\u{a0}"),
        ("\u{3000}a\u{2028}\u{200b} ", "\u{3000}a\u{2028}\u{200b}"),
        ("   ", ""),
        ("", ""),
    ] {
        assert_eq!(text(body), want, "{body:?}");
    }
    for (body, want) in [
        ("a <p> b</p>", "a  b"),
        ("<p>a </p> b", "a  b"),
        (" <p> </p>a", " a"),
        ("a<p> </p> ", "a "),
        ("a <p> </p>", "a  "),
        ("a <p>  </p> <tspan> b</tspan>", "a    b"),
        ("<p>a\n</p> b", "a  b"),
        ("a <p>\n </p>b", "a   b"),
        ("<p> a&#9;&#13;&#10;b </p>", " a   b "),
    ] {
        assert_eq!(pre(body), want, "{body:?}");
    }
}

/// 空白を残すかの決まり（Chrome と同じ）：`text` は受け継がない。
#[test]
fn white_space_does_not_reach_text_by_inheritance() {
    const T: &str = " a  b ";
    let keep = |body: &str| match one(body).text.as_str() {
        " a  b " => true,
        "a b" => false,
        x => panic!("{body}: {x:?}"),
    };
    for (body, want) in [
        (format!("<text>{T}</text>"), false),
        (format!("<text xml:space='preserve'>{T}</text>"), true),
        (format!("<text xml:space='default'>{T}</text>"), false),
        (format!("<text xml:space='PRESERVE'>{T}</text>"), false),
        (format!("<text style='white-space:pre'>{T}</text>"), true),
        (format!("<text style='white-space:pre-wrap'>{T}</text>"), true),
        (format!("<text style='white-space-collapse:preserve'>{T}</text>"), true),
        // CSS が勝つ
        (format!("<text xml:space='preserve' style='white-space:normal'>{T}</text>"), false),
        (format!("<text xml:space='preserve' style='white-space:nowrap'>{T}</text>"), false),
        // 属性の white-space は効く（表示の属性）が、祖先のものは届かない
        (format!("<g xml:space='preserve'><text>{T}</text></g>"), false),
        (format!("<g style='white-space:pre'><text>{T}</text></g>"), false),
        (format!("<g style='white-space:pre'><text style='white-space:inherit'>{T}</text></g>"), true),
        (format!("<g style='white-space:pre'><text style='white-space:unset'>{T}</text></g>"), true),
        (format!("<g style='white-space:pre'><text style='white-space:revert'>{T}</text></g>"), false),
        (format!("<g style='white-space:pre'><text style='white-space:initial'>{T}</text></g>"), false),
        (format!("<g xml:space='preserve'><text style='white-space:inherit'>{T}</text></g>"), false),
        (format!("<text xml:space='preserve' style='white-space:initial'>{T}</text>"), false),
        (format!("<text xml:space='preserve'><tspan>{T}</tspan></text>"), true),
        (format!("<text xml:space='preserve'><tspan xml:space='default'>{T}</tspan></text>"), false),
        (format!("<text xml:space='preserve'><tspan style='white-space:revert'>{T}</tspan></text>"), true),
        (format!("<text><tspan xml:space='preserve'>{T}</tspan></text>"), true),
        // 文字の中の a の xml:space は効かない
        (format!("<text><a xml:space='preserve'>{T}</a></text>"), false),
        (format!("<text><a style='white-space:pre'>{T}</a></text>"), true),
    ] {
        assert_eq!(keep(&body), want, "{body}");
    }
}

/// 空白を残しても折り返す値なら、空白だけの文字の節はないのと同じ（Chrome 159 の字の数と照らした）。
#[test]
fn wrapped_space_only_nodes_vanish() {
    let of = |style: &str, body: &str| one(&format!("<text style='{style}'>{body}</text>")).text;
    const NODE: &str = "a<![CDATA[  ]]>b";
    for (style, kept) in [
        ("white-space:pre", true),
        ("white-space:pre-wrap", false),
        ("white-space:break-spaces", false),
        ("white-space:preserve", false),
        ("white-space:preserve nowrap", true),
        ("white-space-collapse:preserve", true),
        ("white-space-collapse:break-spaces", true),
        ("white-space-collapse:preserve;text-wrap:balance", false),
        ("white-space-collapse:preserve;text-wrap:nowrap balance", true),
        ("white-space:pre;text-wrap-mode:wrap", false),
        ("white-space:pre;text-wrap:initial", false),
        ("white-space:pre;text-wrap:revert", true),
        ("white-space:pre;text-wrap:unset", false),
        ("white-space:pre-wrap;text-wrap-mode:nowrap", true),
        ("white-space:pre-wrap;text-wrap-mode:revert", true),
    ] {
        assert_eq!(of(style, NODE), if kept { "a  b" } else { "ab" }, "{style}");
    }
    for (body, want) in [
        ("<tspan>  </tspan>a", "a"),
        ("<tspan>a</tspan>  ", "a"),
        ("a<tspan>  b</tspan>", "a  b"),
        ("a <!-- -->  <!-- --> b", "a  b"),
        ("a<tspan>&#13;&#9;\n</tspan>b", "ab"),
        ("a<tspan>\u{a0}</tspan>b", "a\u{a0}b"),
        ("a<tspan>\u{200b}</tspan>b", "a\u{200b}b"),
        ("a<tspan style='white-space:pre'>  </tspan>b", "a  b"),
        ("a<tspan style='text-wrap:revert'>  </tspan>b", "ab"),
        ("a<tspan xml:space='preserve'>  </tspan>b", "a  b"),
        ("a<tspan xml:space='default'><tspan style='white-space-collapse:preserve'>  </tspan></tspan>b", "a  b"),
        // まとめる空白は、折り返す値でも消えない
        ("a<tspan style='white-space:normal'>  </tspan>b", "a b"),
    ] {
        assert_eq!(of("white-space:pre-wrap", body), want, "{body}");
    }
    // 前の空白の続きも変えない
    assert_eq!(text("a <tspan style='white-space:pre-wrap'>  </tspan> b"), "a b");
    assert_eq!(text("<tspan style='white-space:pre-wrap'>  </tspan> b"), "b");
}

/// 文字の節の頭の印と、字を持つ要素。
#[test]
fn chars_know_their_element_and_node() {
    let f = one("<text>ab<!-- --> c<tspan> <tspan>d</tspan>e</tspan><a>f</a></text>");
    assert_eq!(f.text, "ab c def");
    assert_eq!(f.owner, [0, 0, 0, 0, 1, 2, 1, 3]);
    assert_eq!(f.first, [true, false, true, false, true, true, true, true]);
    let range: Vec<(u32, u32, u32)> = f.elems.iter().map(|e| (e.parent, e.from, e.to)).collect();
    assert_eq!(range, [(NONE, 0, 8), (0, 4, 7), (1, 5, 6), (0, 7, 8)]);
    // 終わりの空白を捨てると、範囲も縮む
    let f = one("<text>a<tspan> </tspan><tspan> </tspan></text>");
    assert_eq!(f.text, "a");
    let range: Vec<(u32, u32)> = f.elems.iter().map(|e| (e.from, e.to)).collect();
    assert_eq!(range, [(0, 1), (1, 1), (1, 1)]);
    // 頭の空白を捨てた節では、出した最初の字が頭
    assert_eq!(one("<text>a <tspan> b</tspan></text>").first, [true, false, true]);
}

/// 字にならない要素（Chrome と同じ）。
#[test]
fn elements_that_give_no_chars() {
    for (body, want) in [
        ("a<g>b</g>c", "ac"),
        ("a<switch><tspan>b</tspan></switch>c", "ac"),
        ("a<rect width='1' height='1'/><text>b</text>c", "ac"),
        ("a<title>b</title><desc>b</desc><style/>c", "ac"),
        ("a<x:tspan xmlns:x='q'>b</x:tspan>c", "ac"),
        ("a<TSPAN>b</TSPAN>c", "ac"),
        ("a<tspan display='none'>b<tspan>b</tspan></tspan>c", "ac"),
        ("a<tspan requiredExtensions='x'>b</tspan>c", "ac"),
        ("a<a requiredExtensions='x'>b</a>c", "ac"),
        ("a<tspan visibility='hidden' font-size='0'>b</tspan>c", "abc"),
        // a の直下の a だけが消える
        ("<a>a<a>b</a></a>c", "ac"),
        ("<a><tspan>a<a>b</a></tspan></a>c", "abc"),
        // 箱のない要素：tspan は中の字を残し、自分の条件も見ない
        ("a<tspan style='display:contents'>b</tspan>c", "abc"),
        ("a<tspan style='display:contents' requiredExtensions='x'>b</tspan>c", "abc"),
        ("a<a style='display:contents'>b</a>c", "ac"),
        // textPath は text と a の直下だけ
        ("a<textPath>b</textPath>c", "abc"),
        ("<a>a<textPath>b</textPath></a>c", "abc"),
        ("<tspan>a<textPath>b</textPath></tspan>c", "ac"),
        ("a<textPath style='display:contents'>b</textPath>c", "ac"),
    ] {
        assert_eq!(text(body), want, "{body}");
    }
    let tref = "<defs><text id='t'>zz</text></defs><text>a<tref href='#t'/>b</text>";
    assert_eq!(one(tref).text, "ab");
    // 描かない text は渡らない
    assert!(doc("<text display='none'>a</text><text style='display:contents'>a</text>").is_empty());
    assert!(doc("<defs><text>a</text></defs><g requiredExtensions='x'><text>a</text></g>").is_empty());
}

/// 位置の並びの読み（Chrome と同じ）。
#[test]
fn position_lists() {
    let x = |v: &str| {
        let f = one(&format!("<text x='{v}'>abcdef</text>"));
        f.list(f.elems[0].x).to_vec()
    };
    for (v, want) in [
        ("10", &[10.0][..]),
        ("10 20", &[10.0, 20.0]),
        ("10,20 , 30\n40", &[10.0, 20.0, 30.0, 40.0]),
        ("1 2 3 4 5 6 7 8", &[1.0, 2.0, 3.0, 4.0, 5.0, 6.0]),
        ("50% 1em .5 +5 1e1 10PX", &[100.0, 20.0, 0.5, 5.0, 10.0, 10.0]),
        ("10 20,", &[10.0, 20.0]),
        ("10 ", &[10.0]),
        // 空の値で止まる
        (" 10", &[]),
        (",10", &[]),
        ("", &[]),
        ("10,,20", &[10.0]),
        ("10 , , 20", &[10.0]),
        // 読めない値が 1 つでもあれば全体を捨てる（字の数より後ろでも）
        ("10 foo 30", &[]),
        ("10-20", &[]),
        ("5 px", &[]),
        ("10 20;30", &[]),
        ("5%%", &[]),
        ("0x10", &[]),
        ("1 2 3 4 5 6 7 bad", &[]),
        ("inherit", &[]),
        ("10/**/20", &[]),
        ("10\u{a0}20", &[]),
    ] {
        assert_eq!(x(v), want, "{v:?}");
    }
    let f = one("<text y='50%' dy='1em' dx='10% 1'>ab</text>");
    assert!(!f.unsure);
    assert_eq!((f.list(f.elems[0].y), f.list(f.elems[0].dy)), (&[50.0][..], &[20.0][..]));
    assert_eq!(f.list(f.elems[0].dx), [20.0, 1.0]);
    // em は要素の大きさ。字のない要素は読まない。文字の中の a と箱のない tspan の並びは効かない
    let f = one("<text>a<tspan font-size='5' x='1em 2 3'>b</tspan><tspan x='9'/><a x='7' rotate='1'>c</a>\
                 <tspan style='display:contents' x='8' textLength='5'>d</tspan></text>");
    let lists: Vec<Vec<f64>> = f.elems.iter().map(|e| f.list(e.x).to_vec()).collect();
    assert_eq!(lists, [vec![], vec![5.0], vec![], vec![], vec![]]);
    assert!(f.elems.iter().all(|e| e.text_length == 0.0 && f.list(e.rotate).is_empty()));
    assert_eq!(f.elems.iter().map(|e| e.boxless).collect::<Vec<_>>(), [0, 0, 0, 0, 1]);
}

/// `rotate` は SVG の数の並び（壊れていれば全体を捨てる）。
#[test]
fn rotate_lists() {
    for (v, want) in [
        ("30", &[30.0][..]),
        (" 10 , 20,", &[10.0, 20.0]),
        ("10-20", &[10.0, -20.0]),
        ("+10 .5.5", &[10.0, 0.5, 0.5]),
        ("1 2 3 4", &[1.0, 2.0, 3.0]),
        (",10", &[]),
        ("10,,20", &[]),
        ("10 foo", &[]),
        ("10deg", &[]),
        ("", &[]),
    ] {
        let f = one(&format!("<text rotate='{v}'>abc</text>"));
        assert_eq!(f.list(f.elems[0].rotate), want, "{v:?}");
    }
}

#[test]
fn text_length() {
    let of = |attrs: &str| {
        let f = one(&format!("<text {attrs}>ab</text>"));
        (f.elems[0].text_length, f.elems[0].glyphs != 0)
    };
    assert_eq!(of("textLength='50'"), (50.0, false));
    assert_eq!(of("textLength=' 50% ' lengthAdjust='spacingAndGlyphs'"), (100.0, true));
    assert_eq!(of("textLength='2em' lengthAdjust='SpacingAndGlyphs'"), (40.0, false));
    for bad in ["0", "-5", "foo", "50 60", ""] {
        assert_eq!(of(&format!("textLength='{bad}' lengthAdjust='spacingAndGlyphs'")), (0.0, false), "{bad}");
    }
}

/// 末尾の空白を落としたあとも、並びは要素の字の数まで（乱数の文書が見つけた）。
#[test]
fn trailing_space_cuts_the_lists() {
    let f = one(
        "<text x='1 2 3' rotate='1 2'>a<tspan x='5 6' dy='1' textLength='9' lengthAdjust='spacingAndGlyphs'> </tspan></text>",
    );
    assert_eq!((f.text.as_str(), f.elems.len()), ("a", 2));
    let (t, e) = (f.elems[0], f.elems[1]);
    assert_eq!((t.from, t.to, f.list(t.x), f.list(t.rotate)), (0, 1, &[1.0][..], &[1.0][..]));
    assert_eq!((e.from, e.to, e.x.from == e.x.to, e.dy.from == e.dy.to), (1, 1, true, true));
    assert_eq!((e.text_length, e.glyphs), (0.0, 0));
}

/// 入れ子の `a` と `textPath` を描くかは、箱のある祖先で決まる（Chrome 159 の DOM の字の数）。
#[test]
fn links_and_paths_look_at_boxes() {
    for (body, want) in [
        ("<a>x<tspan C>y<a>z</a></tspan></a>", "xy"),
        ("<a>x<tspan C><tspan C>y<a>z</a></tspan></tspan></a>", "xy"),
        ("<a>x<tspan C><tspan>y<a>z</a></tspan></tspan></a>", "xyz"),
        ("<a>x<tspan>y<a>z</a></tspan></a>", "xyz"),
        ("<tspan C>y<a>z</a></tspan>", "yz"),
        ("x<tspan C><tspan C><a>u<tspan C><a>v</a></tspan></a></tspan></tspan>", "xu"),
        ("x<textPath>y<a>z<tspan C><a>w</a></tspan></a></textPath>", "xyz"),
        ("x<tspan C><textPath>y</textPath></tspan>", "x"),
        ("x<tspan C><a><textPath>y</textPath></a></tspan>", "xy"),
        ("x<tspan><a><textPath>y</textPath></a></tspan>", "x"),
        ("x<a><textPath>y<a>w</a></textPath></a>", "xyw"),
        ("x<a><tspan C><textPath>y</textPath></tspan></a>", "x"),
        ("x<textPath>y<textPath>w</textPath></textPath>", "xy"),
    ] {
        assert_eq!(text(&body.replace(" C>", " style='display:contents'>")), want, "{body}");
    }
}

/// 同じ計算した値は番号を使い回す（`from-font` を書いた要素だけは、書体を選ぶ要素が違うので別に持つ）。
#[test]
fn equal_values_are_shared() {
    let ids = |body: &str| {
        let f = one(body);
        let of = |g: &dyn Fn(&FlowElem) -> u32| f.elems.iter().map(g).collect::<Vec<_>>();
        (of(&|e| e.values), of(&|e| e.style), f.values.len(), f.styles.len())
    };
    // 親と同じ・直前と同じ・どちらとも違う
    let body =
        "<text>a<tspan>b</tspan><tspan font-size='9'>c</tspan><tspan font-size='9'>d</tspan><tspan>e</tspan></text>";
    assert_eq!(ids(body), (vec![0, 0, 1, 1, 0], vec![0, 0, 1, 1, 0], 2, 2));
    let from = "style='font-size-adjust:from-font'";
    let body = format!("<text>a<tspan {from}>b<tspan>c</tspan></tspan><tspan {from}>d</tspan></text>");
    let (values, _, n, _) = ids(&body);
    assert_eq!((values, n), (vec![0, 1, 1, 2], 3));
    // 箱のない tspan の印は、番号の違いでなく自分の値で付ける
    let f = one(
        "<text opacity='.5'><tspan style='display:contents'>a<tspan style='display:contents'>b</tspan></tspan></text>",
    );
    assert_eq!(f.elems.iter().map(|e| (e.style, e.boxless)).collect::<Vec<_>>(), [(0, 0), (0, 1), (0, 1)]);
}

/// `text-transform`（語の境と、節をまたぐ動きは Chrome 159 の字の幅と照らした）。
#[test]
fn text_transform() {
    let t = |how: &str, body: &str| one(&format!("<text style='text-transform:{how}'>{body}</text>")).text;
    for (body, want) in [
        ("hello world", "Hello World"),
        ("a.b a:b a,b a-b a+b", "A.B A:B A,B A-B A+B"),
        ("a·b a'b a’b a․b a‧b", "A·b A'b A’b A․b A‧b"),
        ("1'b 1’b 1b a1b a-1b a.1b", "1'B 1’B 1b A1b A-1b A.1b"),
        ("_b a_b a__b 1_b _1b", "_B A_b A__b 1_b _1b"),
        ("ʼb aʼb ʰb ªb", "ʼB Aʼb ʰb ªb"),
        ("e\u{301}a a\u{200d}b a\u{ad}b a\u{200b}b", "E\u{301}a A\u{200d}b A\u{ad}b A\u{200b}B"),
        ("カa 한a a日b", "カA 한A A日B"),
        ("(b) \"b\" $b ²b ½b", "(B) \"B\" $B ²B ½B"),
        ("ßa ﬀa ǆa", "Ssa Ffa ǅa"),
        ("<tspan>he</tspan><tspan>llo</tspan>", "Hello"),
        ("a<!-- -->b", "Ab"),
        ("<tspan display='none'>a</tspan>b", "B"),
        ("a <tspan>b</tspan>", "A B"),
        ("HELLO", "HELLO"),
    ] {
        assert_eq!(t("capitalize", body), want, "{body}");
    }
    for (body, want) in [
        ("HELLO", "hello"),
        ("ΟΔΟΣ ΣΑ", "οδος σα"),
        ("Σ ΑΣ. ΑΣ.Α Α\u{301}Σ\u{301} 1Σ", "σ ας. ασ.α α\u{301}ς\u{301} 1σ"),
        ("ΑΣ<tspan>Α</tspan>", "αςα"),
        ("İ", "i\u{307}"),
    ] {
        assert_eq!(t("lowercase", body), want, "{body}");
    }
    assert_eq!(t("uppercase", "straße ﬁ i"), "STRASSE FI I");
    assert_eq!(t("none", "aB"), "aB");
    // 言語
    let tr = |how: &str, body: &str| one(&format!("<text lang='tr' style='text-transform:{how}'>{body}</text>")).text;
    assert_eq!(tr("uppercase", "iı"), "İI");
    assert_eq!(tr("lowercase", "Iİ I\u{307}a"), "ıi ia");
    assert_eq!(tr("capitalize", "in"), "İn");
    // 属性では効かない。g からは受け継ぐ。tspan の分だけ
    assert_eq!(one("<text text-transform='uppercase'>a</text>").text, "a");
    assert_eq!(one("<g style='text-transform:uppercase'><text>a</text></g>").text, "A");
    assert_eq!(text("a<tspan style='text-transform:uppercase'>b</tspan>c"), "aBc");
    // 位置の並びは、写したあとの字の数まで
    let f = one("<text style='text-transform:uppercase' x='1 2 3 4'>ßa</text>");
    assert_eq!((f.text.as_str(), f.list(f.elems[0].x)), ("SSA", &[1.0, 2.0, 3.0][..]));
}

/// 受け継ぎと、要素ごとの値。
#[test]
fn inherited_values() {
    let f =
        one("<g font-weight='bold' style='font-style:oblique;letter-spacing:10%;word-spacing:1em;font-kerning:none' \
         text-anchor='end' font-family='A, serif' lang='ja'><text font-size='50'>a\
         <tspan font-weight='bolder' font-size='10' style='font-style:italic' xml:lang='en' lang='fr'>b</tspan>\
         <tspan font-weight='lighter' lang='' style='letter-spacing:normal;font-kerning:auto'>c</tspan></text></g>");
    let (t, b, c) = (f.v(0), f.v(1), f.v(2));
    assert_eq!((t.size, t.weight, t.slant, t.angle), (50.0, 700.0, SLANT_OBLIQUE, 14.0));
    // % は使う要素の大きさで、em は書いた要素の大きさで
    assert_eq!((t.letter_spacing(), t.word_spacing()), (5.0, 20.0));
    assert_eq!((b.letter_spacing(), b.word_spacing()), (1.0, 20.0));
    assert_eq!((t.kerning, t.anchor), (KERN_NONE, ANCHOR_END));
    assert_eq!((b.weight, b.slant, b.angle), (900.0, SLANT_ITALIC, 0.0));
    assert_eq!((c.weight, c.letter_spacing(), c.kerning), (400.0, 0.0, 0));
    assert_eq!(f.lang, ["ja", "en", ""]);
    assert!(t.family.set != 0 && t.family == b.family && t.features.set == 0);
}

/// `bolder`・`lighter` の段（CSS Fonts 4 §2.2.1。Chrome と同じ）。
#[test]
fn relative_weights() {
    for (from, bolder, lighter) in [
        (1.0, 400.0, 1.0),
        (99.0, 400.0, 99.0),
        (100.0, 400.0, 100.0),
        (349.0, 400.0, 100.0),
        (350.0, 700.0, 100.0),
        (549.0, 700.0, 100.0),
        (550.0, 900.0, 400.0),
        (749.0, 900.0, 400.0),
        (750.0, 900.0, 700.0),
        (899.0, 900.0, 700.0),
        (900.0, 900.0, 700.0),
        (1000.0, 1000.0, 700.0),
    ] {
        let f = one(&format!(
            "<text font-weight='{from}'>a<tspan font-weight='bolder'>b</tspan><tspan font-weight='lighter'>c</tspan></text>"
        ));
        assert_eq!((f.v(0).weight, f.v(1).weight, f.v(2).weight), (from, bolder, lighter));
    }
}

/// 全体の言葉（`inherit`・`initial`・`unset`・`revert`）。
#[test]
fn wide_words() {
    let f = one("<g style='font-weight:900;font-style:italic;letter-spacing:3px;unicode-bidi:embed'>\
         <text style='font-weight:initial;font-style:unset;letter-spacing:revert;unicode-bidi:inherit'>a\
         <tspan style='all:initial'>b</tspan><tspan>c</tspan></text></g>");
    assert_eq!((f.v(0).weight, f.v(0).slant, f.v(0).letter_spacing(), f.v(0).bidi), (400.0, SLANT_ITALIC, 3.0, 1));
    assert_eq!((f.v(1).weight, f.v(1).slant, f.v(1).letter_spacing(), f.v(1).bidi), (400.0, 0, 0.0, 0));
    // unicode-bidi は受け継がない
    assert_eq!(f.v(2).bidi, 0);
}

/// `font-size-adjust: from-font` は、書いた要素の値の番号を指す（書いた要素の書体で数に直してから受け継ぐ）。
#[test]
fn from_font_points_at_its_element() {
    let f = one(
        "<g font-family='Q' style='font-size-adjust:from-font'><g font-family='R'><text>a<tspan>b</tspan></text></g></g>",
    );
    assert_eq!(f.values.len(), 2);
    for e in 0..2 {
        assert_eq!((f.v(e).adjust_from, f.v(e).adjust_owner), (1, 0));
    }
    assert!(f.values[0].family != f.v(0).family);
    let f = one("<text>a<tspan style='font-size-adjust:from-font'>b<tspan>c</tspan></tspan></text>");
    let own = f.elems[1].values;
    assert_eq!((f.v(0).adjust_from, f.v(1).adjust_owner, f.v(2).adjust_owner), (0, own, own));
    let f = one("<g style='font-size-adjust:from-font'><text style='font-size-adjust:0.5'>a</text></g>");
    assert_eq!((f.values.len(), f.v(0).adjust, f.v(0).adjust_from), (1, 0.5, 0));
}

/// 箱のない `tspan`：文字の値は効き、塗りは箱のある親のもの。
#[test]
fn display_contents_uses_the_box_above() {
    let f = one("<text fill='red'>a<tspan style='display:contents;fill:blue;font-size:10px;opacity:0.5'>b\
         <tspan x='5'>c</tspan></tspan></text>");
    assert_eq!((f.v(1).size, f.v(2).size), (10.0, 10.0));
    let style = |e: usize| &f.styles[f.elems[e].style as usize];
    assert!(style(1).fill == style(0).fill && style(1).opacity == 1.0);
    // 中の要素は、箱のない要素から受け継ぐ
    assert!(style(2).fill != style(0).fill && style(2).opacity == 1.0);
    assert_eq!(f.list(f.elems[2].x), [5.0]);
}

/// M6 の機能の印：絵の変わるものだけ（Chrome 159 で絵を比べた）。
#[test]
fn later_features() {
    for (body, want) in [
        ("<text>a</text>", None),
        ("<text>a<textPath href='#p'>b</textPath></text>", Some(Later::TextPath)),
        ("<text>a<textPath href='#p'><tspan> b</tspan></textPath></text>", Some(Later::TextPath)),
        ("<text>a<textPath href='#p'> </textPath></text>", None),
        ("<text text-decoration='underline'>a</text>", Some(Later::TextDecoration)),
        (
            "<g style='text-decoration:line-through red'><text text-decoration='none'>a</text></g>",
            Some(Later::TextDecoration),
        ),
        ("<text>a<tspan text-decoration='overline'/></text>", None),
        ("<text text-decoration='underline' visibility='hidden'>a</text>", None),
        ("<text style='text-decoration:blink'>a</text>", None),
        ("<text style='text-decoration-color:red'>a</text>", None),
        ("<g dominant-baseline='middle'><text>a</text></g>", Some(Later::Baseline)),
        ("<text dominant-baseline='alphabetic'>a</text>", None),
        ("<g dominant-baseline='middle'><text dominant-baseline='auto'>a</text></g>", None),
        ("<g alignment-baseline='middle'><text>a</text></g>", None),
        ("<text alignment-baseline='middle'>a</text>", Some(Later::Baseline)),
        ("<text>a<tspan baseline-shift='super'>b</tspan></text>", Some(Later::Baseline)),
        ("<text>a<tspan baseline-shift='super'><tspan>b</tspan></tspan></text>", Some(Later::Baseline)),
        ("<text>a<tspan baseline-shift='0%'>b</tspan></text>", None),
        ("<text>a<tspan baseline-shift='10%'>b</tspan></text>", Some(Later::Baseline)),
        ("<text>a<a baseline-shift='5'>b</a></text>", Some(Later::Baseline)),
        ("<text>a<tspan style='display:contents;baseline-shift:5px'>b</tspan></text>", None),
        ("<text>a<tspan style='display:contents;dominant-baseline:middle'>b</tspan></text>", Some(Later::Baseline)),
        ("<g writing-mode='tb'><text>a</text></g>", Some(Later::VerticalText)),
        ("<text writing-mode='vertical-rl' visibility='hidden'>a</text>", Some(Later::VerticalText)),
        ("<text writing-mode='rl'>a</text>", None),
        ("<text direction='rtl'>a</text>", Some(Later::Direction)),
        ("<text unicode-bidi='bidi-override'>a</text>", None),
        ("<text direction='rtl'> </text>", None),
    ] {
        assert_eq!(one(body).later, want, "{body}");
    }
}

/// `use` で写した文字：受け継ぎは使う側から（言語も。ADR-225）。
#[test]
fn text_in_use() {
    let all = doc("<defs><g lang='fr' font-weight='900'><text id='t'>a <tspan lang='de'>b</tspan></text></g></defs>\
         <g lang='ja' font-weight='300'><use href='#t'/></g><use href='#t'/>");
    assert_eq!(all.len(), 2);
    assert_eq!((all[0].text.as_str(), &all[0].lang[..]), ("a b", &["ja".to_string(), "de".to_string()][..]));
    assert_eq!((all[0].v(0).weight, all[1].v(0).weight), (300.0, 400.0));
    assert_eq!(all[1].lang, ["", "de"]);
}

/// 深い入れ子・長い文・たくさんの並びでも、払いが中止の間隔を超えず、手間が大きさに比例する。
#[test]
fn work_is_linear() {
    let work = |svg: &str| {
        let d = crate::doc::parse(svg.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
        let b = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
        let (ids, start) = (FlowIds::new(), core::cell::Cell::new(None));
        walk_build_text(&d, d.refs.wants.as_slice(), &[], &b, &start, &mut |item| {
            let Some(s) = start.take() else { return Ok(()) };
            text_flow(&d, item, &s, &ids, &b).map(|_| ())
        })
        .unwrap();
        assert!(b.max_spend() < CANCEL_INTERVAL);
        b.work()
    };
    let doc = |body: String| format!("<svg xmlns='http://www.w3.org/2000/svg' width='9' height='9'>{body}</svg>");
    let shapes: [&dyn Fn(usize) -> String; 6] = [
        &|n| doc(format!("<text>{}</text>", "a ".repeat(n))),
        &|n| doc(format!("<text>{}</text>", " ".repeat(n))),
        &|n| doc(format!("<text x='{}'>a</text>", "1 ".repeat(n))),
        &|n| doc(format!("<text>{}</text>", "<tspan x='1'>a</tspan>".repeat(n))),
        &|n| doc(format!("<text style='text-transform:lowercase'>{}</text>", "ΑΣ'".repeat(n))),
        // 後ろの字を探す所：`Σ` と飛ばす字だけの並び
        &|n| doc(format!("<text style='text-transform:lowercase'>Α{}</text>", "Σ''''".repeat(n))),
    ];
    for (i, f) in shapes.iter().enumerate() {
        let (a, b) = (work(&f(1000)), work(&f(4000)));
        assert!(b < a * 5, "{i}: {a} {b}");
    }
}
