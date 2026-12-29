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
use crate::doc::walk::walk_build;
use crate::error::{Later, Stage};
use crate::style::ParseOptions;
use crate::style::text_values::{ANCHOR_END, KERN_NONE, SLANT_ITALIC, SLANT_OBLIQUE};
use crate::tree::text::later::of_flow;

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
    /// `later` の節の名前
    later_at: String,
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
    walk_build(&d, d.refs.wants.as_slice(), &[], &b, &start, &mut |item| {
        let Some(s) = start.take() else { return Ok(()) };
        let t = text_flow(&d, item, &s, &ids, &b)?;
        // 基準線は描くので断らないが、動く印（見える字だけ）を同じ表で確かめる
        let moved = t.chars.as_slice().iter().find_map(|c| {
            let e = t.elems.get(c.elem as usize)?;
            let v = t.values.get(e.values as usize)?;
            (e.visible != 0 && v.baseline != 0).then_some((Later::Baseline, e.node))
        });
        let later = of_flow(&t, &b)?.or(moved);
        let mut lang = Vec::new();
        for e in t.elems.as_slice() {
            let v = t.values.get(e.values as usize).unwrap();
            lang.push(String::from_utf8(v.lang(&d.xml, d.input).to_vec()).unwrap());
        }
        out.push(Flow {
            text: t.chars.as_slice().iter().map(|c| c.c).collect(),
            owner: t.chars.as_slice().iter().map(|c| c.elem).collect(),
            first: t.chars.as_slice().iter().map(|c| c.first != 0).collect(),
            elems: t.elems.as_slice().to_vec(),
            values: t.values.as_slice().to_vec(),
            styles: t.styles.as_slice().to_vec(),
            nums: t.nums.as_slice().to_vec(),
            later: later.map(|l| l.0),
            later_at: later.map_or(String::new(), |l| {
                String::from_utf8(d.xml.node(l.1).unwrap().local.of(d.input).to_vec()).unwrap()
            }),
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

/// まとめる空白だけの節は、同じ箱の中で、空白で終わる文字の節のすぐ後ろにあれば、ないのと同じ（残す空白のあとでも 1 つ増えない）。箱のない
/// 要素の境と描かない子は飛ばして見る（字の数は Chrome 159 と照らした）。
#[test]
fn space_only_nodes_after_a_space_vanish() {
    let t = |body: &str| {
        let body =
            body.replace("<c>", "<tspan style='display:contents;white-space:normal'>").replace("</c>", "</tspan>");
        one(&format!("<text style='white-space:pre'>{body}</text>")).text
    };
    for (body, want) in [
        ("a <c> </c>b", "a b"),
        ("a&#9;<c>&#10; </c>b", "a b"),
        ("a&#13;<c> </c>b", "a b"),
        ("a <c> <!-- --> </c>b", "a b"),
        ("a <!-- --><title>t</title><g>x</g><c> </c>b", "a b"),
        ("a <c><tspan display='none'>x</tspan> </c>b", "a b"),
        ("a <c><![CDATA[]]> </c>b", "a b"),
        ("a <![CDATA[]]><c> </c>b", "a b"),
        // 空白で終わらない節・箱のある要素の後ろと中・ほかの字のある節・改行を残す値では残る
        ("a\u{a0}<c> </c>b", "a\u{a0} b"),
        ("a <tspan/><c> </c>b", "a  b"),
        ("<tspan>a </tspan><c> </c>b", "a  b"),
        ("a <tspan style='white-space:normal'> </tspan>b", "a  b"),
        ("a <c> c</c>b", "a  cb"),
        ("a <c><tspan style='display:contents;white-space:pre-line'> </tspan></c>b", "a  b"),
        ("a <c><tspan style='display:contents;white-space:nowrap'> </tspan></c>b", "a b"),
    ] {
        assert_eq!(t(body), want, "{body}");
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
        // 祖先のものは、CSS でも `xml:space` でも届かない（`white-space` の属性はない）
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
    // 縦の % は高さ、lh は要素の行の高さ、vi・vb は要素の書字の向き
    let f = one("<text dy='10%' y='1lh' x='10vi 10vb' style='line-height:3'>ab</text>");
    assert_eq!((f.list(f.elems[0].dy), f.list(f.elems[0].y)), (&[10.0][..], &[60.0][..]));
    assert_eq!(f.list(f.elems[0].x), [20.0, 10.0]);
    let f = one("<text writing-mode='vertical-rl' x='10vi 10vb'>ab</text>");
    assert_eq!(f.list(f.elems[0].x), [10.0, 20.0]);
    // `textPath` は `textLength` だけが効く
    let f = one(
        "<text x='1'>a<textPath href='#p' x='30' y='1' dx='4' dy='2' rotate='20' textLength='9'>b</textPath></text>",
    );
    let e = &f.elems[1];
    assert!([e.x, e.y, e.dx, e.dy, e.rotate].iter().all(|&r| f.list(r).is_empty()) && e.text_length == 9.0);
    // 大きさの決まらない文書の vw は解けない
    let f = flows("<svg xmlns='http://www.w3.org/2000/svg'><text x='10vw' y='5'>a</text><text x='5'>a</text></svg>");
    assert_eq!((f[0].unsure, f[0].list(f[0].elems[0].x), f[0].list(f[0].elems[0].y)), (true, &[][..], &[5.0][..]));
    assert!(!f[1].unsure);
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

/// `textLength` の `var()` は、`use` の中身なら `use` の場所の値で展開する。
#[test]
fn text_length_takes_var() {
    let all = |body: &str| doc(body).iter().map(|f| f.elems[0].text_length).collect::<Vec<_>>();
    assert_eq!(all("<text textLength='var(--l,80)'>ab</text>"), [80.0]);
    assert_eq!(
        all(
            "<defs><text id='t' textLength='var(--l,20)'>ab</text></defs><use href='#t' style='--l:80'/><use href='#t'/>\
             <use href='#t' style='--l:40'/>"
        ),
        [80.0, 20.0, 40.0]
    );
}

/// 位置の並びの `var()`：項に分けてから、項ごとに展開する（Chrome 159 の `getStartPositionOfChar`）。
#[test]
fn position_lists_take_var() {
    let vars = "--l:30;--w:5 30 60;--t:;--s: 30 ;--e:1em;--pc:10%;--c:red;--in:inherit;--v:var(--l);--d:10dvw";
    let x = |v: &str| {
        let f = one(&format!("<g style='{vars}'><text x='{v}' dx='{v}'>abcdef</text></g>"));
        let e = &f.elems[0];
        assert_eq!(f.list(e.x), f.list(e.dx), "{v}");
        f.list(e.x).to_vec()
    };
    for (v, want) in [
        ("var(--l)", &[30.0][..]),
        ("5 var(--l) 160", &[5.0, 30.0, 160.0]),
        ("var(--l),40", &[30.0, 40.0]),
        ("var(--l) , 40", &[30.0, 40.0]),
        ("5&#9;var(--l)&#10;60&#13;7", &[5.0, 30.0, 60.0, 7.0]),
        ("VAR(--l) v\\61r(--v)", &[30.0, 30.0]),
        ("var(--s) 60", &[30.0, 60.0]),
        ("var(--l)/**/ 60", &[30.0, 60.0]),
        ("var(--e) var(--pc)", &[20.0, 20.0]),
        // 使うときに壊れた項は 0
        ("5 var(--no) 60", &[5.0, 0.0, 60.0]),
        ("var(--w) 60", &[0.0, 60.0]),
        ("var(--t) var(--c) var(--in)", &[0.0, 0.0, 0.0]),
        ("var(--l)40", &[0.0]),
        // かっこの中の空白と `,` でも分ける
        ("5 var(--l 60", &[5.0, 30.0, 60.0]),
        ("10 var(--no,30 50", &[10.0, 0.0, 30.0, 50.0]),
        ("var(--l),,40", &[30.0]),
        ("var(--l),", &[30.0]),
        // 書き方の壊れた項か、読めない項があれば全体を捨てる
        ("var(--no,40)", &[]),
        ("var( --l )", &[]),
        ("5var(--l)", &[]),
        ("5 var() 60", &[]),
        ("var(--l) foo", &[]),
        ("foo var(--l)", &[]),
        ("var(--l);40", &[]),
        ("var(--l) !important", &[]),
        ("5 var(--l)!important 60", &[]),
        ("5 var(--d) 60", &[]),
        (",var(--l)", &[]),
        (" var(--l)", &[]),
        // 字の数まで
        ("1 2 3 4 var(--l) 6 7 8", &[1.0, 2.0, 3.0, 4.0, 30.0, 6.0]),
    ] {
        assert_eq!(x(v), want, "{v:?}");
    }
    // 要素の値と、`use` の場所の値
    let f = one("<g style='--l:30;--m:80'><text x='var(--l)' y='var(--m)'>a<tspan x='7 var(--m)' style='--m:9' \
                 textLength='var(--l)'>bc</tspan></text></g>");
    let (t, e) = (f.elems[0], f.elems[1]);
    assert_eq!((f.list(t.x), f.list(t.y)), (&[30.0][..], &[80.0][..]));
    assert_eq!((f.list(e.x), f.list(e.y), e.text_length), (&[7.0, 9.0][..], &[][..], 30.0));
    let all = doc("<defs><text id='t' x='1 var(--l)'>ab</text></defs><use href='#t' style='--l:80'/><use href='#t'/>");
    let lists: Vec<Vec<f64>> = all.iter().map(|f| f.list(f.elems[0].x).to_vec()).collect();
    assert_eq!(lists, [vec![1.0, 80.0], vec![1.0, 0.0]]);
}

/// 末尾の空白を落としたあとも、並びは要素の字の数まで（乱数の文書が見つけた）。
#[test]
fn trailing_space_cuts_the_lists() {
    let f = one(
        "<text x='1 2 3' y='1 2' dx='1 2' dy='1 2' rotate='1 2'>a<tspan x='5 6' dy='1' textLength='9' lengthAdjust='spacingAndGlyphs'> </tspan></text>",
    );
    assert_eq!((f.text.as_str(), f.elems.len()), ("a", 2));
    let (t, e) = (f.elems[0], f.elems[1]);
    assert_eq!((t.from, t.to, f.list(t.x), f.list(t.rotate)), (0, 1, &[1.0][..], &[1.0][..]));
    assert!([t.y, t.dx, t.dy].iter().all(|&r| f.list(r) == [1.0]));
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
        // 節の頭は、直前に出した字が文字なら語の続き、ほかなら語の頭
        ("1<tspan>st</tspan>", "1St"),
        ("H<tspan>2</tspan><tspan>o</tspan>", "H2O"),
        ("l’<tspan>été</tspan> don'<!-- -->t", "L’Été Don'T"),
        ("1<desc/>b a<tspan/>b _<tspan>b</tspan>", "1B Ab _B"),
        ("東京<tspan>tower</tspan> 東京tower", "東京tower 東京Tower"),
        ("カ<tspan>a</tspan> 한<tspan>a</tspan> ʼ<tspan>b</tspan>", "カa 한a ʼb"),
        ("\u{20000}<tspan>a</tspan> \u{1b001}<tspan>a</tspan>", "\u{20000}A \u{1b001}A"),
        ("\u{10400}<tspan>a</tspan> e\u{301}<tspan>a</tspan>", "\u{10400}a E\u{301}A"),
        (
            "\u{10140}<tspan>a</tspan> Ⅷ<tspan>a</tspan> \u{1f170}<tspan>a</tspan> ⓐ<tspan>a</tspan> \u{11700}<tspan>a</tspan>",
            "\u{10140}a ⅧA \u{1f170}a ⒶA \u{11700}A",
        ),
        // 字母と注音は語をつなぎ、西夏文字と補助の漢字は切る
        ("\u{1100}a ㄱa ㄅa", "\u{1100}a ㄱa ㄅa"),
        ("\u{17000}a \u{20000}a a\u{17000}", "\u{17000}A \u{20000}A A\u{17000}"),
        // 前の字に付く字
        ("a\u{ff9e}b \u{ff9e}b a\u{1f3fb}b", "A\u{ff9e}b \u{ff9e}B A\u{1f3fb}b"),
        ("か\u{3099}b a\u{3099}b", "か\u{3099}B A\u{3099}b"),
        // 桁の区切り・語の中の約物
        ("a\u{202f}b \u{202f}b a\u{66b}b", "A\u{202f}b \u{202f}B A\u{66b}b"),
        ("ա՚ա ՚ա a\u{fe13}b \u{fe13}b", "Ա՚ա ՚Ա A\u{fe13}b \u{fe13}B"),
        // 修飾の字と記号
        ("ˆb aˆb ˂b a˂b ˘b a˘b ⓐb", "ˆB Aˆb ˂b A˂b ˘B A˘B Ⓐb"),
    ] {
        assert_eq!(t("capitalize", body), want, "{body}");
    }
    for (body, want) in [
        ("HELLO", "hello"),
        ("ΟΔΟΣ ΣΑ", "οδος σα"),
        ("Σ ΑΣ. ΑΣ.Α Α\u{301}Σ\u{301} 1Σ", "σ ας. ασ.α α\u{301}ς\u{301} 1σ"),
        ("ΑΣ<tspan>Α</tspan>", "αςα"),
        ("Α Σ Α\tΣ", "α σ α σ"),
        ("ⅯΣ ⓂΣ ªΣ ʰΣ", "ⅿς ⓜς ªς ʰσ"),
        ("ΑΣⅯ ΑΣ'ª", "ασⅿ ασ'ª"),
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
    // ギリシャ語の大文字は、節ごとに前後の字を見て、アクセントを落とす（字ごとに幅の違う書体で、Chrome 159 と照らした）
    let of = |lang: &str, how: &str, body: &str| {
        one(&format!("<text x='1 2 3' lang='{lang}' style='text-transform:{how}'>{body}</text>")).text
    };
    for (body, want) in [
        ("Ελληνική Δημοκρατία", "ΕΛΛΗΝΙΚΗ ΔΗΜΟΚΡΑΤΙΑ"),
        ("άυλος μαΐου ή", "ΑΫΛΟΣ ΜΑΪΟΥ Ή"),
        ("άυ ᾳ α\u{301}υ", "ΑΫ ΑΙ ΑΥ\u{308}"),
        ("ς\u{342}υ β\u{301}ι", "ΣΥ ΒΙ"),
        // 分音記号の付いた ι・υ のアクセントは、次の字に効かない。分けて書いたアクセントのために足したものだけは効く
        ("ύι\u{301}υ άϊ\u{301}ι ϊ\u{300}ι άίι", "ΥΪΥ ΑΪΙ ΪΙ ΑΪΙ"),
        ("α\u{300}υ\u{342}ι η\u{300}ύι", "ΑΥ\u{308}Ι\u{308} ΗΥ\u{308}Ϊ"),
        ("ά<tspan>υ</tspan> α<tspan>ή</tspan> ή<!-- -->α", "ΑΥ ΑΉ ΉΑ"),
        ("ά<tspan lang='en'>ά</tspan>a", "ΑΆA"),
        ("ήτα\n ή \tαή", "ΗΤΑ Ή ΑΗ"),
    ] {
        assert_eq!(of("el-GR", "uppercase", body), want, "{body}");
    }
    assert_eq!(of("grc", "uppercase", "ά"), "Ά");
    assert_eq!((of("el", "capitalize", "ήλιος"), of("el", "lowercase", "ΉΣ")), ("Ήλιος".into(), "ής".into()));
    // オランダ語の語頭の `ij`（同じく Chrome 159 と照らした）
    for (body, want) in [
        ("ijs Ijs iJs iJj ijj", "IJs IJs IJs IJj IJj"),
        ("aij 'ij a-ij 1ij ıj", "Aij 'IJ A-IJ 1ij IJ"),
        ("íj\u{301} i\u{301}j\u{301} Íj\u{301}s", "ÍJ\u{301} I\u{301}J\u{301} ÍJ\u{301}s"),
        ("íj ij\u{301} i\u{301}j ij\u{300} íj\u{301}\u{301}", "Íj Ij\u{301} I\u{301}j Ij\u{300} Íj\u{301}\u{301}"),
        ("i\u{200d}j i\u{323}j ìj ij\u{200d}", "I\u{200d}j I\u{323}j Ìj IJ\u{200d}"),
        ("i<tspan>j</tspan> i<!-- -->j i", "Ij Ij I"),
    ] {
        assert_eq!(of("nl", "capitalize", body), want, "{body}");
    }
    assert_eq!(["NL-be", "nl_NL", "nld", "de", ""].map(|l| of(l, "capitalize", "ij")), ["IJ", "IJ", "Ij", "Ij", "Ij"]);
    assert_eq!((of("nl", "uppercase", "ij"), of("nl", "lowercase", "IJ")), ("IJ".into(), "ij".into()));
    // 要素ごとの言語（`a` と `textPath` のものも）
    let up = |body: &str| one(&format!("<text style='text-transform:uppercase'>i{body}</text>")).text;
    assert_eq!(up("<a lang='tr'>i</a>i"), "IİI");
    assert_eq!(up("<textPath lang='tr'>i<tspan xml:lang='en'>i</tspan></textPath>"), "IİI");
    // 属性では効かない。g からは受け継ぐ。tspan の分だけ
    assert_eq!(one("<text text-transform='uppercase'>a</text>").text, "a");
    assert_eq!(one("<g style='text-transform:uppercase'><text>a</text></g>").text, "A");
    assert_eq!(text("a<tspan style='text-transform:uppercase'>b</tspan>c"), "aBc");
    // 位置の並びは、写したあとの字の数まで
    let f = one("<text style='text-transform:uppercase' x='1 2 3 4'>ßa</text>");
    assert_eq!((f.text.as_str(), f.list(f.elems[0].x)), ("SSA", &[1.0, 2.0, 3.0][..]));
}

/// `text-transform: math-auto`：文字の節が 1 字だけなら、数式の斜体の字に替える（字の対応は 808 字を、節の切れ方は字の数を、Chrome 159 と
/// 照らした）。
#[test]
fn single_char_nodes_become_math_italic() {
    let t = |body: &str| one(&format!("<text style='text-transform:math-auto'>{body}</text>")).text;
    for (from, to) in [
        ("A", '\u{1d434}'),
        ("Z", '\u{1d44d}'),
        ("a", '\u{1d44e}'),
        ("g", '\u{1d454}'),
        ("h", '\u{210e}'),
        ("i", '\u{1d456}'),
        ("z", '\u{1d467}'),
        ("ı", '\u{1d6a4}'),
        ("ȷ", '\u{1d6a5}'),
        ("Α", '\u{1d6e2}'),
        ("Ρ", '\u{1d6f2}'),
        ("ϴ", '\u{1d6f3}'),
        ("Σ", '\u{1d6f4}'),
        ("Ω", '\u{1d6fa}'),
        ("∇", '\u{1d6fb}'),
        ("α", '\u{1d6fc}'),
        ("ς", '\u{1d70d}'),
        ("ω", '\u{1d714}'),
        ("∂", '\u{1d715}'),
        ("ϵ", '\u{1d716}'),
        ("ϑ", '\u{1d717}'),
        ("ϰ", '\u{1d718}'),
        ("ϕ", '\u{1d719}'),
        ("ϱ", '\u{1d71a}'),
        ("ϖ", '\u{1d71b}'),
        ("&#x78;", '\u{1d465}'),
        ("<![CDATA[x]]>", '\u{1d465}'),
    ] {
        assert_eq!(t(from), to.to_string(), "{from}");
    }
    for same in ["@", "[", "`", "{", "1", "é", "\u{390}", "\u{3a2}", "Ϊ", "ϊ", "\u{3b0}", "あ", "\u{1d465}", "xy"] {
        assert_eq!(t(same), same);
    }
    assert_eq!((t(" x ").as_str(), t("x ").as_str(), t("x\u{301}").as_str()), ("x", "x", "x\u{301}"));
    assert_eq!(t("x<!-- -->y<tspan>h</tspan>"), "\u{1d465}\u{1d466}\u{210e}");
    assert_eq!(t("<tspan style='text-transform:none'>x</tspan>y"), "x\u{1d466}");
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
    assert_eq!((t.letter_spacing(1.0), t.word_spacing(1.0)), (5.0, 20.0));
    assert_eq!((b.letter_spacing(1.0), b.word_spacing(1.0)), (1.0, 20.0));
    assert_eq!((t.kerning, t.anchor), (KERN_NONE, ANCHOR_END));
    assert_eq!((b.weight, b.slant, b.angle), (900.0, SLANT_ITALIC, 0.0));
    assert_eq!((c.weight, c.letter_spacing(1.0), c.kerning), (400.0, 0.0, 0));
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
    assert_eq!((f.v(0).weight, f.v(0).slant, f.v(0).letter_spacing(1.0), f.v(0).bidi), (400.0, SLANT_ITALIC, 3.0, 1));
    assert_eq!((f.v(1).weight, f.v(1).slant, f.v(1).letter_spacing(1.0), f.v(1).bidi), (400.0, 0, 0.0, 0));
    // unicode-bidi は受け継がない
    assert_eq!(f.v(2).bidi, 0);
}

/// どの値も、祖先のものを受け継ぎ、`initial` で初期の値に戻る（受け継がないものは `inherit` のときだけ写す）。
#[test]
fn every_value_inherits_and_resets() {
    let mut decls = vec![
        ("font-weight", "700"),
        ("font-stretch", "condensed"),
        ("font-style", "italic"),
        ("font-style", "oblique 20deg"),
        ("font-family", "\"A\""),
        ("font-feature-settings", "\"smcp\""),
        ("font-variation-settings", "\"wght\" 5"),
        ("font-size-adjust", "0.5"),
        ("font-size-adjust", "cap-height 1"),
        ("font-size-adjust", "from-font"),
        ("letter-spacing", "3px"),
        ("letter-spacing", "10%"),
        ("word-spacing", "3px"),
        ("word-spacing", "10%"),
        ("font-variant-caps", "small-caps"),
        ("font-variant-ligatures", "none"),
        ("font-variant-numeric", "ordinal"),
        ("font-variant-east-asian", "ruby"),
        ("font-variant-position", "sub"),
        ("font-synthesis-weight", "none"),
        ("font-synthesis-style", "none"),
        ("font-synthesis-small-caps", "none"),
        ("font-optical-sizing", "none"),
        ("font-kerning", "none"),
        ("text-spacing-trim", "space-all"),
        ("text-rendering", "optimizeSpeed"),
        ("text-anchor", "middle"),
        ("direction", "rtl"),
        ("text-transform", "uppercase"),
        ("dominant-baseline", "middle"),
    ];
    let inherited = decls.len();
    decls.extend([("unicode-bidi", "embed"), ("alignment-baseline", "middle"), ("baseline-shift", "5px")]);
    for (i, (name, value)) in decls.into_iter().enumerate() {
        let of = |v: &str| format!("<text style='{name}:{v}'>a</text>");
        let all = doc(&format!(
            "<text>a</text><g style='{name}:{value}'><text>a</text>{}{}{}{}</g>",
            of("initial"),
            of("inherit"),
            of("unset"),
            of("revert")
        ));
        let v: Vec<TextValues> = all.iter().map(|f| *f.v(0)).collect();
        assert!(v[0] == v[2] && v[0] != v[3], "{name}: {value}");
        let plain = if i < inherited { v[3] } else { v[0] };
        assert!(v[1] == plain && v[4] == plain && v[5] == plain, "{name}: {value}");
    }
}

/// 宣言から読む値（言葉の番号・数）。
#[test]
fn values_read_from_declarations() {
    let v = |decl: &str| *one(&format!("<text style='{decl}'>a</text>")).v(0);
    // 割合を掛けて有限でなくなる字の間は 0（文字の大きさは 10,000 px で頭打ちなので、割合の側を大きくする）
    let far = v("font-size:1e30px;letter-spacing:1e307%;word-spacing:-1e307%");
    assert_eq!((far.letter_spacing(1.0), far.word_spacing(1.0)), (0.0, 0.0));
    assert!(v("font-size:16px;letter-spacing:1e300%").letter_spacing(1.0) > 1e290 && far.size == 1e4);
    for (i, w) in ["auto", "optimizeSpeed", "optimizeLegibility", "geometricPrecision"].iter().enumerate() {
        assert_eq!(usize::from(v(&format!("text-rendering:{w}")).rendering), i, "{w}");
    }
    for (w, n) in [
        ("normal", 0),
        ("embed", 1),
        ("isolate", 2),
        ("bidi-override", 3),
        ("isolate-override", 4),
        ("plaintext", 5),
        ("-webkit-isolate", 2),
        ("-webkit-isolate-override", 4),
        ("-webkit-plaintext", 5),
    ] {
        assert_eq!(v(&format!("unicode-bidi:{w}")).bidi, n, "{w}");
    }
    for (w, n) in [
        ("ultra-condensed", 50.0),
        ("extra-condensed", 62.5),
        ("condensed", 75.0),
        ("semi-condensed", 87.5),
        ("normal", 100.0),
        ("semi-expanded", 112.5),
        ("expanded", 125.0),
        ("extra-expanded", 150.0),
        ("ultra-expanded", 200.0),
        ("33%", 33.0),
    ] {
        assert_eq!(v(&format!("font-stretch:{w}")).stretch, n, "{w}");
    }
    for (w, slant, angle) in [
        ("normal", 0, 0.0),
        ("italic", SLANT_ITALIC, 0.0),
        ("oblique", SLANT_OBLIQUE, 14.0),
        ("oblique 0deg", 0, 0.0),
        ("oblique -20deg", SLANT_OBLIQUE, -20.0),
    ] {
        assert_eq!((v(&format!("font-style:{w}")).slant, v(&format!("font-style:{w}")).angle), (slant, angle), "{w}");
    }
    for (w, anchor) in [("start", 0), ("middle", 1), ("end", ANCHOR_END)] {
        assert_eq!(v(&format!("text-anchor:{w}")).anchor, anchor, "{w}");
    }
    for (w, kern) in [("auto", 0), ("normal", 1), ("none", KERN_NONE)] {
        assert_eq!(v(&format!("font-kerning:{w}")).kerning, kern, "{w}");
    }
    let x = v("font-synthesis-weight:none");
    let y = v("font-synthesis-style:none");
    let z = v("font-synthesis-small-caps:none");
    assert_eq!((x.synth, y.synth, z.synth, x.optical), ([0, 1, 1], [1, 0, 1], [1, 1, 0], 1));
    let x =
        v("font-variant:small-caps none lining-nums ruby sub;font-optical-sizing:none;text-spacing-trim:trim-start");
    assert_eq!(x.variant, crate::style::text::VariantSet::default(), "font-variant の none は単独だけ");
    assert_eq!((x.optical, x.trim), (0, crate::style::text::TRIM_START));
    let x = v("font-variant:all-small-caps no-contextual lining-nums ruby sub").variant;
    use crate::style::text as t;
    let ligatures = t::LIG_OFF << t::LIG_CONTEXTUAL;
    assert_eq!((x.caps, x.ligatures, x.numeric), (t::CAPS_ALL_SMALL, ligatures, t::NUM_LINING));
    assert_eq!((x.east_asian, x.position), (t::EA_RUBY, t::POS_SUB));
    let metrics: Vec<u8> = ["none", "0.5", "cap-height .5", "ch-width .5", "ic-width .5", "ic-height .5"]
        .iter()
        .map(|w| v(&format!("font-size-adjust:{w}")).adjust_metric)
        .collect();
    let mut kinds = metrics.clone();
    kinds.dedup();
    assert_eq!(kinds.len(), 6, "{metrics:?}");
    // 長さ：`style` 属性は単位のない数も受ける。em は自分の大きさ、vi は自分の書字の向き
    assert_eq!((v("letter-spacing:3").letter_spacing(1.0), v("word-spacing:-3").word_spacing(1.0)), (3.0, -3.0));
    let x = v("font-size:10px;letter-spacing:2em;word-spacing:10vi");
    assert_eq!((x.letter_spacing(1.0), x.word_spacing(1.0)), (20.0, 20.0));
    assert_eq!(v("writing-mode:vertical-rl;letter-spacing:10vi").letter_spacing(1.0), 10.0);
}

/// 並びの単位は、書いた要素自身の値で解く：行の高さ・書字の向き・文字の大きさ。% は入れ子の svg の表示の領域。
#[test]
fn position_lists_use_their_own_element() {
    let f = one("<text>a<tspan x='1lh 1em' dx='10vi' rotate='7' textLength='5' style='line-height:30px;font-size:8px;\
         writing-mode:vertical-rl'>bc</tspan></text>");
    let e = f.elems[1];
    assert_eq!((f.list(e.x), f.list(e.dx)), (&[30.0, 8.0][..], &[10.0][..]));
    assert_eq!((f.list(e.rotate), e.text_length, f.elems[0].text_length), (&[7.0][..], 5.0, 0.0));
    let f = one("<svg width='50' height='20'><text x='50%' y='50%' letter-spacing='10%'>a</text></svg>");
    assert_eq!((f.list(f.elems[0].x), f.list(f.elems[0].y)), (&[25.0][..], &[10.0][..]));
    // 字のない要素の属性は読まない（解けない長さの印も付かない）
    let open = |body: &str| {
        flows(&format!("<svg xmlns='http://www.w3.org/2000/svg'><rect width='9' height='9'/>{body}</svg>"))[0].unsure
    };
    assert!(open("<text>a<tspan x='1vw'>b</tspan></text>"));
    assert!(!open("<text>a<tspan x='1vw'/></text>") && !open("<text x='1%'>a</text>"));
    // `xml:lang` は、書いた順に依らず `lang` に勝つ
    let f = one("<text lang='fr' xml:lang='ja'>a<tspan xml:lang='de' lang='en'>b</tspan></text>");
    assert_eq!(f.lang, ["ja", "de"]);
}

/// `font-size-adjust: from-font` は、書いた要素の値の番号を指す（書いた要素の書体で数に直してから受け継ぐ）。
#[test]
fn from_font_points_at_its_element() {
    let f = one(
        "<g font-family='Q' style='font-size-adjust:from-font'><g font-family='R'><text>a<tspan>b</tspan></text></g></g>",
    );
    assert_eq!(f.values.len(), 2);
    for e in 0..2 {
        assert_eq!((f.v(e).adjust_from, f.v(e).adjust_owner, f.values[0].adjust_owner), (1, 0, 0));
    }
    assert!(f.values[0].family != f.v(0).family);
    let f = one("<text>a<tspan style='font-size-adjust:from-font'>b<tspan>c</tspan></tspan></text>");
    let own = f.elems[1].values;
    assert_eq!((f.v(0).adjust_from, f.v(1).adjust_owner, f.v(2).adjust_owner), (0, own, own));
    let f = one("<text style='font-size-adjust:from-font'>a<tspan font-weight='700'>b</tspan></text>");
    assert_eq!((f.elems[0].values, f.v(0).adjust_owner, f.v(1).adjust_owner), (0, 0, 0));
    let f = one("<g><g><text style='font-size-adjust:from-font'>a</text></g></g>");
    assert_eq!((f.values.len(), f.v(0).adjust_from, f.v(0).adjust_owner), (1, 1, 0));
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
    // 可視だけは、箱のない要素のもの
    let f = one(
        "<text visibility='hidden'>a<tspan style='display:contents;visibility:visible'>b<tspan>c</tspan></tspan></text>",
    );
    assert_eq!(f.elems.iter().map(|e| e.visible).collect::<Vec<_>>(), [0, 1, 1]);
    let f = one(
        "<text>a<tspan style='display:contents;visibility:hidden'>b</tspan><tspan visibility='hidden'>c</tspan></text>",
    );
    assert_eq!(f.elems.iter().map(|e| e.visible).collect::<Vec<_>>(), [1, 0, 0]);
}

/// M6 の機能の印：絵の変わるものだけ（Chrome 159 で絵を比べた）。
#[test]
fn later_features() {
    for (body, want) in [
        ("<text>a</text>", None),
        ("<text>a<textPath href='#p'>b</textPath></text>", None),
        ("<text writing-mode='tb'>a<textPath href='#p'>b</textPath></text>", Some(Later::TextPath)),
        ("<text>a<textPath href='#p'><tspan> b</tspan></textPath></text>", None),
        ("<text>a<textPath href='#p'> </textPath></text>", None),
        ("<text text-decoration='underline'>a</text>", None),
        ("<g style='text-decoration:line-through red'><text text-decoration='none'>a</text></g>", None),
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
        // 揃えとずらしは別々に効く（打ち消さない）
        ("<text>a<tspan alignment-baseline='middle' baseline-shift='0'>b</tspan></text>", Some(Later::Baseline)),
        ("<text>a<tspan alignment-baseline='middle' baseline-shift='inherit'>b</tspan></text>", Some(Later::Baseline)),
        ("<text>a<tspan alignment-baseline='alphabetic' baseline-shift='0'>b</tspan></text>", None),
        ("<text>a<tspan baseline-shift='0%'>b</tspan></text>", None),
        ("<text>a<tspan baseline-shift='10%'>b</tspan></text>", Some(Later::Baseline)),
        ("<text>a<a baseline-shift='5'>b</a></text>", Some(Later::Baseline)),
        ("<text>a<tspan style='display:contents;baseline-shift:5px'>b</tspan></text>", None),
        // 箱のない要素の線と基準線は、直の字には効かない。基準線は中の要素が受け継ぐ
        ("<text>a<tspan style='display:contents;dominant-baseline:middle'>b</tspan></text>", None),
        (
            "<text>a<tspan style='display:contents;dominant-baseline:middle'><tspan>b</tspan></tspan></text>",
            Some(Later::Baseline),
        ),
        ("<text>a<tspan style='display:contents;text-decoration:underline'>b<tspan>c</tspan></tspan></text>", None),
        // 線は受け継がないが、`inherit` は親の書いた線を写す（箱のない親のものも）
        (
            "<g style='display:contents;text-decoration:underline'><text style='text-decoration:inherit'>a</text></g>",
            None,
        ),
        (
            "<text><tspan style='display:contents;text-decoration:underline'>\
             <tspan style='text-decoration-line:inherit'>b</tspan></tspan></text>",
            None,
        ),
        (
            "<text><tspan style='display:contents;text-decoration:underline'><tspan style='display:contents;text-decoration:inherit'>\
             <a style='text-decoration:inherit'>b</a></tspan></tspan></text>",
            None,
        ),
        (
            "<text><tspan style='display:contents;text-decoration:underline'><tspan>\
             <tspan style='text-decoration:inherit'>b</tspan></tspan></tspan></text>",
            None,
        ),
        (
            "<text visibility='hidden' text-decoration='underline'>a\
             <tspan style='display:contents;visibility:visible'>b</tspan></text>",
            None,
        ),
        (
            "<text visibility='hidden' dominant-baseline='hanging'>a\
             <tspan style='display:contents;visibility:visible'>b</tspan></text>",
            Some(Later::Baseline),
        ),
        (
            "<text dominant-baseline='middle'><tspan style='display:contents;dominant-baseline:alphabetic'>b</tspan></text>",
            Some(Later::Baseline),
        ),
        // 中の `auto` は `text` の基準線に従う（途中の tspan のものではない）
        ("<text dominant-baseline='hanging'><tspan dominant-baseline='auto'>a</tspan></text>", Some(Later::Baseline)),
        (
            "<text dominant-baseline='hanging'><tspan style='dominant-baseline:initial'>a</tspan></text>",
            Some(Later::Baseline),
        ),
        (
            "<text dominant-baseline='hanging'><tspan dominant-baseline='alphabetic'>\
             <tspan dominant-baseline='auto'>a</tspan></tspan></text>",
            Some(Later::Baseline),
        ),
        ("<text dominant-baseline='hanging'><tspan dominant-baseline='alphabetic'>a</tspan></text>", None),
        ("<text dominant-baseline='hanging'><tspan dominant-baseline='use-script'>a</tspan></text>", None),
        ("<text visibility='hidden' dominant-baseline='hanging'>a</text>", None),
        // `no-change`・`reset-size` は、箱のある親の決まった基準線
        ("<text dominant-baseline='no-change'>a<tspan dominant-baseline='reset-size'>b</tspan></text>", None),
        (
            "<text dominant-baseline='hanging'><tspan dominant-baseline='no-change'>a</tspan></text>",
            Some(Later::Baseline),
        ),
        (
            "<text>a<a dominant-baseline='middle'><tspan dominant-baseline='reset-size'><tspan>b</tspan></tspan></a></text>",
            Some(Later::Baseline),
        ),
        ("<g dominant-baseline='hanging'><text dominant-baseline='reset-size'>a</text></g>", Some(Later::Baseline)),
        (
            "<text dominant-baseline='hanging'><tspan dominant-baseline='alphabetic'>\
             <tspan dominant-baseline='no-change'>a</tspan></tspan></text>",
            None,
        ),
        (
            "<text><tspan style='display:contents;dominant-baseline:hanging'>\
             <tspan dominant-baseline='no-change'>a</tspan></tspan></text>",
            None,
        ),
        (
            "<g dominant-baseline='middle'><g style='display:contents;dominant-baseline:alphabetic'>\
             <text dominant-baseline='no-change'>a</text></g></g>",
            Some(Later::Baseline),
        ),
        (
            "<text dominant-baseline='hanging'><tspan style='display:contents;dominant-baseline:alphabetic'>\
             <tspan dominant-baseline='no-change'>a</tspan></tspan></text>",
            Some(Later::Baseline),
        ),
        (
            "<text dominant-baseline='hanging'><tspan style='display:contents;dominant-baseline:auto'>\
             <tspan>a</tspan></tspan></text>",
            Some(Later::Baseline),
        ),
        // `alignment-baseline` は書いた要素の直の字だけ、`baseline-shift` は中の全部
        ("<text alignment-baseline='hanging'><tspan>a</tspan></text>", None),
        ("<text>a<tspan alignment-baseline='middle'>b</tspan></text>", Some(Later::Baseline)),
        (
            "<text alignment-baseline='middle'><tspan alignment-baseline='inherit'>a</tspan></text>",
            Some(Later::Baseline),
        ),
        ("<text alignment-baseline='middle'><tspan style='display:contents'>a</tspan></text>", Some(Later::Baseline)),
        ("<text alignment-baseline='baseline' baseline-shift='baseline'>a</text>", None),
        ("<text alignment-baseline='alphabetic' dominant-baseline='middle'>a</text>", None),
        (
            "<text dominant-baseline='middle'><tspan alignment-baseline='alphabetic' dominant-baseline='auto'>a</tspan></text>",
            Some(Later::Baseline),
        ),
        ("<g baseline-shift='5'><text>a</text></g>", None),
        ("<text baseline-shift='5'><tspan baseline-shift='0'>a</tspan></text>", Some(Later::Baseline)),
        // 箱のない要素の線は、`text` の外でも中へ届かない
        ("<g style='display:contents;text-decoration:underline'><text>a</text></g>", None),
        ("<text>a<tspan dominant-baseline='hanging'><tspan dominant-baseline='auto'>b</tspan></tspan></text>", None),
        ("<g writing-mode='sideways-lr'><text>a</text></g>", Some(Later::VerticalText)),
        ("<text writing-mode='sideways-lr' visibility='hidden'>a</text>", Some(Later::VerticalText)),
        ("<text writing-mode='rl'>a</text>", None),
        ("<text direction='rtl'>a</text>", None),
        ("<text>a<tspan direction='rtl'>b</tspan></text>", None),
        ("<text>a<tspan writing-mode='tb'>b</tspan></text>", None),
        ("<text writing-mode='tb'>a</text>", None),
        ("<text unicode-bidi='bidi-override'>a</text>", None),
        ("<text direction='rtl'> </text>", None),
        ("<text writing-mode='sideways-lr'><tspan writing-mode='lr'>a</tspan></text>", Some(Later::VerticalText)),
        ("<text>a<tspan style='direction:rtl;unicode-bidi:embed'>b</tspan></text>", None),
        // 重なれば、表の上の行。`text` の値が、字の順より先
        ("<text writing-mode='sideways-lr' baseline-shift='5'>a</text>", Some(Later::VerticalText)),
        ("<text>a<textPath href='#p' writing-mode='tb' direction='rtl'>b</textPath></text>", None),
        ("<text>a<tspan direction='rtl' baseline-shift='5'>b</tspan></text>", Some(Later::Baseline)),
        ("<text>a<tspan baseline-shift='5' text-decoration='underline'>b</tspan></text>", Some(Later::Baseline)),
        ("<text>a<tspan baseline-shift='5'>b</tspan><tspan writing-mode='tb'>c</tspan></text>", Some(Later::Baseline)),
    ] {
        assert_eq!(one(body).later, want, "{body}");
    }
    // 印の要素は、その機能を使う最初の字の要素
    let f = one("<text>a<tspan>b</tspan><a baseline-shift='5'>c</a><tspan baseline-shift='5'>d</tspan></text>");
    assert_eq!(f.later_at, "a");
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
    // 規則は、写した木の中で当て直す（写しの外の祖先を見る規則は効かない）：`text` の祖先・`text`・中の要素
    let all = doc("<style>.a g{letter-spacing:3px}.a text{font-weight:700}.a tspan{font-size:9px}</style>\
         <g class='a'><g id='g'><text>a<tspan>b</tspan></text></g></g><use href='#g'/>");
    let of = |f: &Flow| (f.v(0).letter_spacing(1.0), f.v(0).weight, f.v(1).size);
    assert_eq!(all.iter().map(of).collect::<Vec<_>>(), [(3.0, 700.0, 9.0), (0.0, 400.0, 20.0)]);
    // `use` に書いた相対の値は 1 度だけ効く
    let all = doc("<defs><text id='t'>a</text><g id='g'><text>a</text></g></defs>\
         <use href='#t' font-weight='bolder'/><g font-weight='300'><use href='#g' font-weight='bolder'/></g>");
    assert_eq!(all.iter().map(|f| f.v(0).weight).collect::<Vec<_>>(), [700.0, 400.0]);
}

/// ほかの名前空間の `text` は文字とみない（文字だけの値も、属性の表も持たない）。
#[test]
fn foreign_text_is_not_text() {
    let holds = |body: &str| {
        let svg = format!("<svg xmlns='http://www.w3.org/2000/svg' xmlns:q='urn:q' width='9' height='9'>{body}</svg>");
        crate::doc::parse(svg.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap().styles.text
    };
    assert!(holds("<g><text/></g>") && !holds("<q:text>a</q:text><tspan>a</tspan>"));
}

/// トルコ語の小文字：`I` に付く上の点は、間にほかの位置の記号があっても、点のある i にまとめる（Chrome 159 の字の数）。
#[test]
fn turkic_dots() {
    for (from, tr, en) in [
        ("I\u{307}x", "ix", "i\u{307}x"),
        ("Ix", "ıx", "ix"),
        ("I\u{327}\u{307}x", "i\u{327}x", "i\u{327}\u{307}x"),
        ("I\u{301}\u{307}x", "ı\u{301}\u{307}x", "i\u{301}\u{307}x"),
        ("I\u{5bf}\u{307}\u{307}", "i\u{5bf}\u{307}", "i\u{5bf}\u{307}\u{307}"),
        ("II\u{327}\u{307}I\u{327}", "ıi\u{327}ı\u{327}", "ii\u{327}\u{307}i\u{327}"),
        ("x\u{307}", "x\u{307}", "x\u{307}"),
    ] {
        for (lang, want) in [("tr", tr), ("az", tr), ("en", en)] {
            let f = one(&format!("<text lang='{lang}' style='text-transform:lowercase'>{from}</text>"));
            assert_eq!(f.text, want, "{lang} {from:?}");
        }
    }
}

/// 語の境と語の終わりの `Σ` の決まりを、すべての字で凍らせる（決まりは、割り当てのある字の全部を Chrome 159 と照らして決めた）。
#[test]
fn word_tables_match_the_digest() {
    let budget = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let mut h = blake3::Hasher::new();
    for c in (0..=0x0010_ffff).filter_map(char::from_u32) {
        let mut bits = WordState::after(Some(c)) as u32;
        for from in [WordState::Out, WordState::Head, WordState::Letter, WordState::Digit, WordState::Middle] {
            let mut to = from;
            let head = to.advance(c);
            bits = bits << 4 | (to as u32) << 1 | u32::from(head);
        }
        let mut buf = [0; 4];
        let after = cased_after(c.encode_utf8(&mut buf).as_bytes(), 0, &budget).unwrap();
        h.update(
            &(bits << 3 | u32::from(is_cased(c)) << 2 | u32::from(is_case_ignorable(c)) << 1 | u32::from(after))
                .to_le_bytes(),
        );
    }
    assert_eq!(h.finalize().to_hex().as_str(), "472e5acc2f4087ac27b8232ca4780423e556ffb1c2829ab321434aae09fd4362");
}

/// 深い入れ子・長い文・たくさんの並びでも、払いが中止の間隔を超えず、手間が大きさに比例する。
#[test]
fn work_is_linear() {
    let work = |svg: &str| {
        let d = crate::doc::parse(svg.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
        let b = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
        let (ids, start) = (FlowIds::new(), core::cell::Cell::new(None));
        walk_build(&d, d.refs.wants.as_slice(), &[], &b, &start, &mut |item| {
            let Some(s) = start.take() else { return Ok(()) };
            of_flow(&text_flow(&d, item, &s, &ids, &b)?, &b).map(|_| ())
        })
        .unwrap();
        assert!(b.max_spend() < CANCEL_INTERVAL);
        b.work()
    };
    let doc = |body: String| format!("<svg xmlns='http://www.w3.org/2000/svg' width='9' height='9'>{body}</svg>");
    let attrs = |n: usize| (0..n).map(|i| format!("a{i}='' ")).collect::<String>();
    let used = |n: usize| "<use href='#t'/>".repeat(n);
    let shapes: [&dyn Fn(usize) -> String; 11] = [
        &|n| doc(format!("<text>{}</text>", "a ".repeat(n))),
        &|n| doc(format!("<text>{}</text>", " ".repeat(n))),
        &|n| doc(format!("<text x='{}'>a</text>", "1 ".repeat(n))),
        &|n| doc(format!("<text>{}</text>", "<tspan x='1'>a</tspan>".repeat(n))),
        &|n| doc(format!("<text style='text-transform:lowercase'>{}</text>", "ΑΣ'".repeat(n))),
        // 後ろの字を探す所：`Σ` と飛ばす字だけの並び
        &|n| doc(format!("<text style='text-transform:lowercase'>Α{}</text>", "Σ''''".repeat(n))),
        // 属性の多い要素と、たくさんの文字の節・要素・`use` の写し
        &|n| {
            doc(format!("<text {}lang='tr' style='text-transform:uppercase'>{}</text>", attrs(n), "a<!---->".repeat(n)))
        },
        &|n| {
            doc(format!("<g {}lang='tr' style='text-transform:uppercase'>{}</g>", attrs(n), "<text>a</text>".repeat(n)))
        },
        &|n| doc(format!("<defs><g id='t' {}><text>a</text></g></defs>{}", attrs(n), used(n))),
        &|n| doc(format!("<defs><text id='t' {}x='1'>a</text></defs>{}", attrs(n), used(n))),
        // 描かない要素
        &|n| doc(format!("<text>a{}</text>", "<tspan display='none'/>".repeat(n))),
    ];
    for (i, f) in shapes.iter().enumerate() {
        let (a, b) = (work(&f(1000)), work(&f(4000)));
        assert!(b < a * 5, "{i}: {a} {b}");
    }
    // 払いの下の限り：字・要素・値・使い回し・写し・属性の走査のどれも払う
    let n = 1000u64;
    let of = |attrs: &str, body: &str| work(&doc(format!("<text {attrs}>{}</text>", body.repeat(1000))));
    let (none, upper) = (of("", "a"), of("style='text-transform:uppercase'", "a"));
    // 字を読む・置く・出した字を見る、の 1 度ずつ（置き場の伸びの分は 1 字ごとの限りに入れない）
    let chars = |k: usize| work(&doc(format!("<text>{}</text>", "a".repeat(k))));
    assert!(chars(2000) - chars(1100) >= 900 * (cost::TEXT_CHAR + 2 * cost::OP_STEP));
    assert!(upper - none >= n * cost::UNICODE_UPPER);
    let lower = of("style='text-transform:lowercase'", "a");
    assert!(lower - none >= n * cost::UNICODE_CASE);
    let sigma = of("style='text-transform:lowercase'", "Σ'''");
    assert!(sigma >= n * (4 * (cost::TEXT_CHAR + cost::UNICODE_CASE) + 3 * cost::TEXT_CHAR));
    // 点を探す所は、間の記号を 1 つずつ見る
    let dots = |lang: &str| of(&format!("lang='{lang}' style='text-transform:lowercase'"), "I\u{327}\u{327}\u{327}");
    assert!(dots("tr") - dots("en") >= (n - 1) * 4 * cost::TEXT_CHAR, "{} {}", dots("tr"), dots("en"));
    // 閉じた数：たどりの 1 歩ずつ（要素と終わり）・要素・計算した値・文字の値・2 つの使い回し・印の確かめ（宣言の数はそろえる）
    let spans = of("", "<tspan fill='none'/>");
    let hidden = of("", "<tspan display='none'/>");
    assert!(hidden >= n * cost::TEXT_ELEM);
    assert!(spans - hidden >= n * (cost::TEXT_VALUES + 2 * cost::TEXT_SHARE), "{spans} {hidden}");
    // 文字の値の読みは、文字でない宣言も 1 つずつ見る（描かない要素は読まない）
    let set = "fill:red;stroke:red;opacity:1;fill-opacity:1;stroke-width:1;stroke-opacity:1;stroke-linecap:butt;cx:1";
    let read = |style: &str| {
        let on = of("", &format!("<tspan style='{style}'/>"));
        on - of("", &format!("<tspan style='display:none;{style}'/>"))
    };
    assert!(read(set) - read("") >= 8 * n * cost::OP_STEP, "{} {}", read(set), read(""));
    let list = |k: usize| work(&doc(format!("<text x='{}'>a</text>", "1 ".repeat(k))));
    assert!(list(2000) - list(1000) >= 2 * n * cost::OP_STEP);
    let gap = |k: usize| work(&doc(format!("<text x='1{}'>a</text>", " ".repeat(k))));
    assert!(gap(2000) - gap(1000) >= n * cost::OP_STEP);
}
