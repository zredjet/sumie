#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::indexing_slicing,
    clippy::unwrap_used
)]

use super::*;
use crate::cancel::Never;
use crate::style::ParseOptions;

/// id ごとの（たどった要素, 使う塗りの fill・stroke）。
type Rows = Vec<(String, WalkItem, Used, Used)>;

fn run(svg: &str) -> Rows {
    let d = crate::doc::parse(svg.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
    let b = Budget::new(crate::error::Stage::Build, u64::MAX, u64::MAX, &Never);
    let mut out = Vec::new();
    walk(&d, &b, &mut |v| {
        let n = d.xml().node(v.node).unwrap();
        let id = d.xml().attr(d.input(), n, NS_NONE, b"id", &b)?.map(|x| String::from_utf8_lossy(x).to_string());
        let fill = used_paint(&d, v.node, &v.computed.fill, true, v.computed.color, &b)?;
        let stroke = used_paint(&d, v.node, &v.computed.stroke, false, v.computed.color, &b)?;
        if let Some(id) = id {
            out.push((id, *v, fill, stroke));
        }
        Ok(())
    })
    .unwrap();
    assert!(b.max_spend() < crate::budget::CANCEL_INTERVAL);
    out
}

fn get<'a>(rows: &'a Rows, id: &str) -> &'a (String, WalkItem, Used, Used) {
    rows.iter().find(|r| r.0 == id).unwrap_or_else(|| panic!("{id} がない"))
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

fn ctm(r: &(String, WalkItem, Used, Used)) -> [f64; 6] {
    let t = r.1.ctm;
    [t.a, t.b, t.c, t.d, t.e, t.f]
}

fn ctm_is(r: &(String, WalkItem, Used, Used), want: [f64; 6]) {
    let got = ctm(r);
    assert!(got.iter().zip(want).all(|(&a, b)| close(a, b)), "{}：{got:?} ≠ {want:?}", r.0);
}

const X: &str = r#"xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink""#;

#[test]
fn inheritance_and_current_color() {
    let rows = run(&format!(
        r##"<svg {X} width="100" height="100"><g id="g" fill="currentColor" color="red" stroke="blue" stroke-opacity="25%" opacity=".5">
        <rect id="a" color="#0000ff"/><rect id="b" style="color: currentColor"/><rect id="c" fill-opacity="2" opacity="-1"/>
        <rect id="d" fill="inherit" stroke="initial"/></g></svg>"##
    ));
    // currentColor は受け継いだ先の color で解く（CSS Color 4）
    assert_eq!(get(&rows, "a").2, Used::Color(Color { r: 0.0, g: 0.0, b: 255.0, a: 1.0 }));
    assert_eq!(get(&rows, "g").2, Used::Color(Color { r: 255.0, g: 0.0, b: 0.0, a: 1.0 }));
    // color の currentColor は inherit
    assert_eq!(get(&rows, "b").2, Used::Color(Color { r: 255.0, g: 0.0, b: 0.0, a: 1.0 }));
    // 不透明度は 0〜1 に収め、opacity は受け継がない
    let c = get(&rows, "c").1.computed;
    assert_eq!((c.fill_opacity, c.stroke_opacity, c.opacity), (1.0, 0.25, 0.0));
    assert_eq!(get(&rows, "a").1.computed.opacity, 1.0);
    // inherit・initial
    assert_eq!(get(&rows, "d").3, Used::None);
    assert_eq!(get(&rows, "d").2, Used::Color(Color { r: 255.0, g: 0.0, b: 0.0, a: 1.0 }));
}

#[test]
fn lengths_resolve_in_context() {
    let rows = run(&format!(
        r##"<svg {X} width="300" height="400" viewBox="0 0 30 40" style="font-size: 20px; line-height: 1.5">
        <g font-size="10" style="line-height: 2"><rect id="em" stroke-width="0.5em"/><rect id="lh" style="stroke-width: 1lh"/>
        <rect id="rem" style="stroke-width: 1rem"/><rect id="rlh" style="stroke-width: 1rlh"/><rect id="ex" stroke-width="1ex"/></g>
        <rect id="pct" stroke-width="10%"/><rect id="vw" style="stroke-width: 10vw"/>
        <g font-size="larger"><rect id="larger" stroke-width="1em"/></g><g font-size="x-large"><rect id="xl" stroke-width="1em"/></g>
        <g font-size="50%"><rect id="half" stroke-width="1em"/></g></svg>"##
    ));
    let w = |id: &str| get(&rows, id).1.computed.stroke_width;
    assert!(close(w("em"), 5.0));
    assert!(close(w("lh"), 20.0));
    // rem・rlh は根の要素の文字の大きさ・行の高さ
    assert!(close(w("rem"), 20.0));
    assert!(close(w("rlh"), 30.0));
    assert!(close(w("ex"), 5.0));
    // % は viewBox の対角 ÷ √2（50 ÷ √2）
    assert!(close(w("pct"), 50.0 / core::f64::consts::SQRT_2 / 10.0), "{}", w("pct"));
    // vw は文書の大きさ
    assert!(close(w("vw"), 30.0));
    // 言葉は既定の大きさ（12）から、larger は親の 1.2 倍
    assert!(close(w("larger"), 24.0));
    assert!(close(w("xl"), 18.0));
    assert!(close(w("half"), 10.0));
}

#[test]
fn transforms_and_viewports() {
    let rows = run(&format!(
        r##"<svg {X} width="100" height="50" viewBox="0 0 20 10">
        <g id="g" transform="translate(1 2)"><rect id="r" transform="scale(2)"/></g>
        <rect id="o" transform="rotate(90)" transform-origin="10 10"/>
        <rect id="css" style="transform: translate(1px, 50%) rotate(0.25turn)"/>
        <rect id="box" style="transform: rotate(10deg); transform-box: fill-box"/>
        <rect id="pctbox" style="transform: translate(50%); transform-box: fill-box"/>
        <defs><rect id="inDefs"/></defs><use id="u" xlink:href="#inDefs" x="5" y="1" transform="rotate(90)"/>
        <svg id="s" x="2" y="2" width="4" height="4" viewBox="0 0 2 2"><rect id="in"/></svg>
        <svg id="s0" width="0"><rect id="in0"/></svg></svg>"##
    ));
    // 根の viewBox の変形（5 倍）× 祖先 × 自分
    ctm_is(get(&rows, "g"), [5.0, 0.0, 0.0, 5.0, 5.0, 10.0]);
    ctm_is(get(&rows, "r"), [10.0, 0.0, 0.0, 10.0, 5.0, 10.0]);
    // transform-origin のまわりの回転：(0, 0) は (20, 0) に（根の 5 倍を掛けて (100, 0)）
    ctm_is(get(&rows, "o"), [0.0, 5.0, -5.0, 0.0, 100.0, 0.0]);
    // CSS の transform：50% は参照の箱（view-box：viewBox の 20 × 10）の高さ
    ctm_is(get(&rows, "css"), [0.0, 5.0, -5.0, 0.0, 5.0, 25.0]);
    // 外接矩形の要る箱は解けない印（単位の行列なら解ける）
    assert!(!get(&rows, "box").1.ctm_known);
    assert!(!get(&rows, "pctbox").1.ctm_known);
    assert!(get(&rows, "r").1.ctm_known);
    // use は自分の変形のあとに x・y
    ctm_is(get(&rows, "u"), [0.0, 5.0, -5.0, 0.0, -5.0, 25.0]);
    // 入れ子の svg：自分には表示の領域の変形を含めず、子に x・y と viewBox（2 倍）
    ctm_is(get(&rows, "s"), [5.0, 0.0, 0.0, 5.0, 0.0, 0.0]);
    ctm_is(get(&rows, "in"), [10.0, 0.0, 0.0, 10.0, 10.0, 10.0]);
    assert!(get(&rows, "s").1.rendered && get(&rows, "in").1.rendered);
    // 幅 0 の入れ子の svg は描かない
    assert!(!get(&rows, "s0").1.rendered && !get(&rows, "in0").1.rendered);
}

/// CSS の個別の変形（translate → rotate → scale のあとに transform）と 3 次元の関数（原点の移動まで含めた 4 × 4 から 2 次元の
/// 6 項。ADR-113 (1)・ADR-114 (8)。値は単位 A の照らしで Chrome と全画素が同じになった形）。
#[test]
fn css_individual_and_3d_transforms() {
    let rows = run(&format!(
        r##"<svg {X} width="100" height="100">
        <rect id="t" style="translate: 50px 50px"/>
        <rect id="r" style="rotate: 90deg; transform-origin: 0 0"/>
        <rect id="s" style="scale: 2; transform-origin: 0 0"/>
        <rect id="order" style="translate: 50px 50px; rotate: 90deg; scale: 2; transform-origin: 0 0"/>
        <rect id="then" style="translate: 50px 0; transform: rotate(90deg); transform-origin: 0 0"/>
        <rect id="pct" style="translate: 10% 20%"/>
        <g style="translate: 5px 6px"><rect id="inh" style="translate: inherit"/></g>
        <rect id="bad" style="translate: 10px 20px 30%; rotate: 1 2 deg; scale: a"/>
        <rect id="ry" style="transform: rotateY(60deg); transform-origin: 0 0"/>
        <rect id="pz" style="transform: perspective(100px) translateZ(50px); transform-origin: 0 0"/>
        <rect id="pzo" style="transform: perspective(100px) translateZ(50px); transform-origin: 50px 50px"/>
        <rect id="m3" style="transform: matrix3d(1,0.2,0,0, 0.1,1,0,0, 0,0,1,0, 5,10,30,1)"/>
        <rect id="rx" style="rotate: x 60deg; transform-origin: 0 0"/>
        <rect id="oz" style="transform: rotateY(90deg); transform-origin: 0 0 10px"/>
        </svg>"##
    ));
    ctm_is(get(&rows, "t"), [1.0, 0.0, 0.0, 1.0, 50.0, 50.0]);
    ctm_is(get(&rows, "r"), [0.0, 1.0, -1.0, 0.0, 0.0, 0.0]);
    ctm_is(get(&rows, "s"), [2.0, 0.0, 0.0, 2.0, 0.0, 0.0]);
    // T × R × S：(1, 0) → (2, 0) → (0, 2) → (50, 52)
    ctm_is(get(&rows, "order"), [0.0, 2.0, -2.0, 0.0, 50.0, 50.0]);
    ctm_is(get(&rows, "then"), [0.0, 1.0, -1.0, 0.0, 50.0, 0.0]);
    // % は参照の箱（view-box：100 × 100）
    ctm_is(get(&rows, "pct"), [1.0, 0.0, 0.0, 1.0, 10.0, 20.0]);
    ctm_is(get(&rows, "inh"), [1.0, 0.0, 0.0, 1.0, 10.0, 12.0]);
    // 壊れた値は捨てる
    ctm_is(get(&rows, "bad"), [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    // rotateY(60deg) は横が cos 60（0.5）
    ctm_is(get(&rows, "ry"), [0.5, 0.0, 0.0, 1.0, 0.0, 0.0]);
    // 遠近は w の行を捨てる：原点 0 0 なら絵を変えず、原点 50 50 なら (−25, −25) ずれる
    ctm_is(get(&rows, "pz"), [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    ctm_is(get(&rows, "pzo"), [1.0, 0.0, 0.0, 1.0, -25.0, -25.0]);
    // matrix3d の 16 の数は列の順
    ctm_is(get(&rows, "m3"), [1.0, 0.2, 0.1, 1.0, 5.0, 10.0]);
    ctm_is(get(&rows, "rx"), [1.0, 0.0, 0.0, 0.5, 0.0, 0.0]);
    // transform-origin の z：rotateY(90deg) で (−10 の z を回して) x に −10 … T(0,0,10)·R·T(0,0,−10) の m03 は 10·sin 90 の向き
    let oz = ctm(get(&rows, "oz"));
    assert!(close(oz[0], 0.0) && close(oz[4], -10.0), "{oz:?}");
    for id in ["t", "order", "pzo", "m3", "oz"] {
        assert!(get(&rows, id).1.ctm_known, "{id}");
    }
}

/// display: contents：g・use・入れ子の svg は箱を作らずに子を描き（変形・x・y・viewBox・切り取りは使わない。受け継ぎは残る）、
/// ほかの要素は none と同じ（Chrome と同じ。ADR-114 (8)）。
#[test]
fn display_contents() {
    let rows = run(&format!(
        r##"<svg {X} width="100" height="100">
        <g id="g" transform="translate(50 0)" fill="green" style="display:contents"><rect id="gr"/></g>
        <defs><rect id="ref"/></defs><use id="u" href="#ref" x="50" style="display:contents"/>
        <svg id="s" width="50" height="50" viewBox="0 0 10 10" style="display:contents"><rect id="sr" width="10%"/></svg>
        <rect id="r" style="display:contents"/>
        <a id="a" style="display:contents"><rect id="ar"/></a>
        </svg>"##
    ));
    ctm_is(get(&rows, "gr"), [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    assert!(get(&rows, "g").1.contents && get(&rows, "gr").1.rendered);
    // 受け継ぎは残る
    assert_eq!(get(&rows, "gr").2, Used::Color(Color { r: 0.0, g: 128.0, b: 0.0, a: 1.0 }));
    // use の x は使わない
    ctm_is(get(&rows, "ref"), [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    // 入れ子の svg の viewBox と表示の領域は使わない（% は根の 100 × 100）
    ctm_is(get(&rows, "sr"), [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    assert_eq!(get(&rows, "sr").1.viewport, Some((100.0, 100.0)));
    assert!(!get(&rows, "s").1.clips);
    // ほかの要素は none と同じ
    assert!(!get(&rows, "r").1.rendered);
    assert!(!get(&rows, "a").1.rendered && !get(&rows, "ar").1.rendered);
}

#[test]
fn rendered_subtrees() {
    let rows = run(&format!(
        r##"<svg {X} width="10" height="10"><g id="none" display="none"><rect id="under"/></g><defs><rect id="def"/></defs>
        <switch><rect id="fr" systemLanguage="fr"/><rect id="any"/><rect id="late"/></switch>
        <foo id="unknown"><rect id="inUnknown"/></foo><g id="vis" visibility="hidden"><rect id="hid"/><rect id="shown" visibility="visible"/></g>
        <clipPath id="clip"><rect id="inClip"/></clipPath><rect id="plain"><rect id="inRect"/></rect>
        <g id="zero" transform="matrix(0 0 0 0 0 0)"><rect id="inZero"/></g><text id="t"><tspan id="ts"/></text></svg>"##
    ));
    let r = |id: &str| get(&rows, id).1.rendered;
    // 図形の子・逆にできない変形の部分木も描かない
    for id in
        ["none", "under", "def", "fr", "late", "unknown", "inUnknown", "clip", "inClip", "inRect", "zero", "inZero"]
    {
        assert!(!r(id), "{id}");
    }
    for id in ["any", "vis", "hid", "shown", "plain", "t", "ts"] {
        assert!(r(id), "{id}");
    }
    // visibility は受け継ぐ
    assert_eq!(get(&rows, "hid").1.computed.visibility, crate::style::computed::HIDDEN);
    assert_eq!(get(&rows, "shown").1.computed.visibility, crate::style::computed::VISIBLE);
}

#[test]
fn paint_servers_and_fallbacks() {
    let rows = run(&format!(
        r##"<svg {X} width="10" height="10"><defs><linearGradient id="lg"/><pattern id="p"><rect id="self" fill="url(#p)"/></pattern></defs>
        <rect id="a" fill="url(#lg)" stroke="url('#missing') #00ff00"/><rect id="b" fill="url(#a) none" stroke="url(#a)"/>
        <rect id="c" fill="url(other.svg#lg) currentColor" color="#ff0000"/><rect id="e" style="fill: url(\23 lg)"/></svg>"##
    ));
    assert!(matches!(get(&rows, "a").2, Used::Server(_)));
    assert_eq!(get(&rows, "a").3, Used::Color(Color { r: 0.0, g: 255.0, b: 0.0, a: 1.0 }));
    // 塗りの参照先でない要素は代わり（書いていなければ none）
    assert_eq!(get(&rows, "b").2, Used::None);
    assert_eq!(get(&rows, "b").3, Used::None);
    // 外の文書は読まずに代わり
    assert_eq!(get(&rows, "c").2, Used::Color(Color { r: 255.0, g: 0.0, b: 0.0, a: 1.0 }));
    // escape を解いて引く
    assert!(matches!(get(&rows, "e").2, Used::Server(_)));
    // 輪で取り除いた塗り
    assert!(matches!(get(&rows, "self").2, Used::Cut(_)));
}

/// 根の要素が名前空間のない `svg` の文書は、名前空間のない要素を SVG の要素として読む（usvg と同じ。ADR-78 (2)）。
#[test]
fn namespace_less_root_svg_is_svg() {
    let rows = run(
        r##"<svg width="20" height="10" viewBox="0 0 10 5"><style>#a{fill:red}</style><rect id="a" width="5" height="5"/><g id="g" fill="#00ff00"><rect id="b"/></g><g xmlns=""><rect id="c"/></g></svg>"##,
    );
    assert!(get(&rows, "a").1.rendered && get(&rows, "b").1.rendered);
    assert_eq!(get(&rows, "a").2, Used::Color(Color { r: 255.0, g: 0.0, b: 0.0, a: 1.0 }));
    assert_eq!(get(&rows, "b").2, Used::Color(Color { r: 0.0, g: 255.0, b: 0.0, a: 1.0 }));
    ctm_is(get(&rows, "a"), [2.0, 0.0, 0.0, 2.0, 0.0, 0.0]);
    // xmlns="" を書いた部分木は名前空間なしのまま（描かない）
    assert!(!get(&rows, "c").1.rendered);
    // 根に xmlns="" を書いた文書・根が svg でない文書は名前空間なし
    for doc in [
        r#"<svg xmlns="" width="10" height="10"><rect id="d"/></svg>"#,
        r#"<foo><svg width="10" height="10"><rect id="d"/></svg></foo>"#,
    ] {
        let rows = run(doc);
        assert!(!get(&rows, "d").1.rendered, "{doc}");
    }
    // 大きさも読む
    let d = crate::doc::parse(b"<svg width=\"20\" height=\"10\"/>", &ParseOptions::DEFAULT, &Never).unwrap();
    assert_eq!(d.size().map(|s| (s.width, s.height)), Some((20.0, 10.0)));
}

/// 幅か高さが 0 の viewBox の svg は描かない（大きさは viewBox がないものとして決める。ADR-78 (7)）。
#[test]
fn zero_view_box_is_not_drawn() {
    let rows = run(&format!(
        r##"<svg {X} width="10" height="10"><svg id="s" viewBox="0 0 0 10"><rect id="in"/></svg><rect id="out"/></svg>"##
    ));
    assert!(!get(&rows, "s").1.rendered && !get(&rows, "in").1.rendered);
    assert!(get(&rows, "out").1.rendered);
    let src = format!(r##"<svg {X} id="root" width="10" height="10" viewBox="0 0 10 0"><rect id="r"/></svg>"##);
    let rows = run(&src);
    assert!(!get(&rows, "root").1.rendered && !get(&rows, "r").1.rendered);
    let d = crate::doc::parse(src.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
    assert_eq!(d.size().map(|s| (s.width, s.height)), Some((10.0, 10.0)));
}

/// 内容のモデル：文字の外の tspan・stop・fe…、文字の中の rect は描かない（Chrome・usvg と同じ。文書の 1 回目のレビュー）。
#[test]
fn content_model() {
    let rows = run(&format!(
        r##"<svg {X} width="10" height="10"><tspan id="ts"/><stop id="st"/><feFlood id="fe"/><text id="t"><tspan id="in"/><a id="ta"><tspan id="ats"/></a><rect id="r"/></text><a id="oa"><rect id="ar"/></a></svg>"##
    ));
    for id in ["ts", "st", "fe", "r"] {
        assert!(!get(&rows, id).1.rendered, "{id}");
    }
    for id in ["t", "in", "ta", "ats", "oa", "ar"] {
        assert!(get(&rows, id).1.rendered, "{id}");
    }
}

/// 根の svg の変形は viewBox の変形の外側に掛ける（usvg・Chrome と同じ。文書の 1 回目のレビュー）。
#[test]
fn root_transform_applies() {
    let rows = run(&format!(
        r##"<svg {X} width="100" height="100" viewBox="0 0 50 50" transform="translate(30 30)"><rect id="r"/></svg>"##
    ));
    ctm_is(get(&rows, "r"), [2.0, 0.0, 0.0, 2.0, 30.0, 30.0]);
}

/// 計算した値の受け継ぎの細部（文書の 1 回目のレビュー）：stroke-width の % は割合のまま受け継いで使う要素の表示の領域で
/// 解き、`transform: inherit` は原点を掛ける前の行列を受け継いで自分の原点を掛け、`transform-box: inherit` は親の箱。
#[test]
fn inherited_details() {
    let rows = run(&format!(
        r##"<svg {X} width="200" height="200"><g stroke-width="10%" stroke="black"><svg width="20" height="20"><rect id="sw" width="10" height="10"/></svg></g>
        <g style="transform: rotate(90deg); transform-origin: 50px 50px"><rect id="ti" style="transform: inherit"/></g>
        <g style="transform-box: fill-box"><rect id="tb" style="transform-box: inherit; transform: rotate(90deg)"/></g></svg>"##
    ));
    assert!(close(get(&rows, "sw").1.computed.stroke_width, 2.0), "{}", get(&rows, "sw").1.computed.stroke_width);
    // (0, -20)〜(10, -10) の矩形は x 90〜100・y 10〜20 に（Chrome と同じ）
    let t = get(&rows, "ti").1.ctm;
    let at = |x: f64, y: f64| (t.a * x + t.c * y + t.e, t.b * x + t.d * y + t.f);
    let (p, q) = (at(0.0, -20.0), at(10.0, -10.0));
    assert!(close(p.0, 100.0) && close(p.1, 20.0) && close(q.0, 90.0) && close(q.1, 10.0), "{p:?} {q:?}");
    assert!(!get(&rows, "tb").1.ctm_known);
    // 大きさを中身で決める文書の入れ子の svg・use の x・y の % は 100 × 100 で解く（usvg の既定の大きさ。ADR-99 (1)）
    let rows = run(&format!(
        r##"<svg {X}><svg id="s" x="10%" width="50" height="50"><rect id="r"/></svg><use id="u" href="#r" x="20%"/><rect id="ok"/></svg>"##
    ));
    assert!(get(&rows, "s").1.ctm_known && get(&rows, "r").1.ctm_known && get(&rows, "u").1.ctm_known);
    assert!(close(get(&rows, "r").1.ctm.e, 10.0), "{:?}", get(&rows, "r").1.ctm);
    assert!(get(&rows, "ok").1.ctm_known);
}

/// 文字の大きさと行の高さに ∞・NaN を入れない（あふれた値は書かなかったものとする。文書の 3 回目のレビュー）。
#[test]
fn font_sizes_stay_finite() {
    let deep = format!(
        "<svg {X} width=\"10\" height=\"10\"><style>g{{font-size:300%}} rect{{line-height:0}}</style>{}<rect id=\"r\"/>{}</svg>",
        "<g>".repeat(700),
        "</g>".repeat(700)
    );
    for svg in [
        deep,
        format!(
            r#"<svg {X} width="10" height="10"><g id="g" style="font-size:1e308%"><rect id="r" style="line-height:0; stroke-width: 1lh"/></g></svg>"#
        ),
    ] {
        let rows = run(&svg);
        let c = get(&rows, "r").1.computed;
        assert!(c.font_size.is_finite() && c.line_height.is_finite() && c.stroke_width.is_finite(), "{c:?}");
    }
}

/// lh の単位・言葉の文字の大きさ・大きな変形の入れ子でも、計算した値と根からの変形は有限（文書の 4 回目のレビュー）。
#[test]
fn computed_values_stay_finite_at_extremes() {
    let rows = run(&format!(
        r#"<svg {X} width="10" height="10"><g style="line-height:1e300px"><g style="line-height:1e10lh"><rect id="a" style="stroke-width:1lh"/></g></g>
        <g transform="scale(1e200)"><g transform="scale(1e200)"><rect id="b"/></g></g></svg>"#
    ));
    let a = get(&rows, "a").1.computed;
    assert!(a.line_height.is_finite() && a.stroke_width.is_finite(), "{a:?}");
    let b = get(&rows, "b").1;
    assert!(ctm(get(&rows, "b")).iter().all(|x| x.is_finite()) && !b.rendered && !b.ctm_known);
    // 呼び手の大きな既定の文字の大きさと言葉
    let opts = ParseOptions {
        style: crate::style::StyleDefaults { font_size: 1e308, ..crate::style::StyleDefaults::USVG },
        ..ParseOptions::DEFAULT
    };
    let svg = format!(r#"<svg {X} width="10" height="10"><rect id="c" style="font-size:xx-large"/></svg>"#);
    let d = crate::doc::parse(svg.as_bytes(), &opts, &Never).unwrap();
    let b = Budget::new(crate::error::Stage::Build, u64::MAX, u64::MAX, &Never);
    walk(&d, &b, &mut |v| {
        assert!(v.computed.font_size.is_finite() && v.computed.line_height.is_finite(), "{:?}", v.computed);
        Ok(())
    })
    .unwrap();
}

/// `transform-origin: initial` は CSS の初期の値 50% 50%（参照の箱は view-box。Chrome と同じ。文書の 4 回目のレビュー）。
#[test]
fn transform_origin_initial_is_center() {
    let rows = run(&format!(
        r#"<svg {X} width="100" height="50"><rect id="r" style="transform: rotate(180deg); transform-origin: initial"/></svg>"#
    ));
    // (50, 25) のまわりの半回転：原点は (100, 50) へ
    ctm_is(get(&rows, "r"), [-1.0, 0.0, 0.0, -1.0, 100.0, 50.0]);
}

/// 根の svg の `transform-origin` の既定は表示の領域の真ん中で、参照の箱は `transform-box` に依らず表示の領域の箱
/// （UA の規則の 0 0 は根の svg に当たらない。Chrome と同じ。ADR-85 (1)）。入れ子の svg は 0 0 のまま。
#[test]
fn root_transform_origin_is_center() {
    let rows = run(&format!(
        r##"<svg {X} id="root" width="100" height="50" viewBox="0 0 50 25" transform="rotate(90)"><rect id="r"/>
        <svg id="in" transform="rotate(90)" width="10" height="10"/></svg>"##
    ));
    // (50, 25) のまわりの 4 分の 1 回転
    ctm_is(get(&rows, "root"), [0.0, 1.0, -1.0, 0.0, 75.0, -25.0]);
    ctm_is(get(&rows, "r"), [0.0, 2.0, -2.0, 0.0, 75.0, -25.0]);
    // 入れ子の svg は UA の規則の 0 0 のまわりに自分の 4 分の 1 回転（根と合わせて半回転）
    ctm_is(get(&rows, "in"), [-2.0, 0.0, 0.0, -2.0, 75.0, -25.0]);
    let rows = run(&format!(
        r##"<svg {X} id="root" width="100" height="50" transform="rotate(90)" style="transform-origin: 0 0"/>"##
    ));
    ctm_is(get(&rows, "root"), [0.0, 1.0, -1.0, 0.0, 0.0, 0.0]);
    // 参照の箱は表示の領域の箱なので、fill-box でも % が解ける
    let rows = run(&format!(
        r##"<svg {X} id="root" width="100" height="50" style="transform-box: fill-box; transform-origin: 100% 0; transform: rotate(90deg)"/>"##
    ));
    let root = get(&rows, "root");
    assert!(root.1.ctm_known);
    ctm_is(root, [0.0, 1.0, -1.0, 0.0, 100.0, -100.0]);
}

/// `transform-origin: inherit`・`transform: inherit` は割合を割合のまま受け継ぎ、自分の参照の箱（最も近い表示の領域）で
/// 解く（CSS Transforms 1・Chrome と同じ。根の inherit は初期の値 50% 50%。文書の 6 回目のレビュー。ADR-87 (2)）。
#[test]
fn percentages_inherit_as_percentages() {
    // 根の viewBox の 50% は (50, 50)（文書の画素の (100, 100) でない）
    let rows = run(&format!(
        r##"<svg {X} width="200" height="200" viewBox="0 0 100 100"><rect id="r" style="transform-origin: inherit; transform: rotate(90deg)"/></svg>"##
    ));
    ctm_is(get(&rows, "r"), [0.0, 2.0, -2.0, 0.0, 200.0, 0.0]);
    // 入れ子の svg の 50% 50% を受け継いだ子は、入れ子の viewBox（10 × 10）で解く
    let rows = run(&format!(
        r##"<svg {X} width="100" height="100"><svg width="100" height="100" viewBox="0 0 10 10" style="transform-origin: 50% 50%"><rect id="r" style="transform-origin: inherit; transform: rotate(90deg)"/></svg></svg>"##
    ));
    ctm_is(get(&rows, "r"), [0.0, 10.0, -10.0, 0.0, 100.0, 0.0]);
    // 割合の平行移動も受け継いだ要素の箱で解く：入れ子の svg の 20% は外の 100 の 20、中の rect の 20% は 10 の 2
    let rows = run(&format!(
        r##"<svg {X} width="100" height="100"><svg width="100" height="100" viewBox="0 0 10 10" style="transform: translate(20%, 0)"><rect id="r" style="transform: inherit"/></svg></svg>"##
    ));
    ctm_is(get(&rows, "r"), [10.0, 0.0, 0.0, 10.0, 40.0, 0.0]);
    // 根の inherit は初期の値 50% 50%
    let rows = run(&format!(
        r##"<svg {X} id="root" width="200" height="200" style="transform: scale(.5); transform-origin: inherit"/>"##
    ));
    ctm_is(get(&rows, "root"), [0.5, 0.0, 0.0, 0.5, 50.0, 50.0]);
    // 割合を解く箱のない要素（fill-box）が割合を受け継ぐと解けない
    let rows = run(&format!(
        r##"<svg {X} width="100" height="100"><g style="transform: translate(20%, 0)"><rect id="r" style="transform-box: fill-box; transform: inherit"/></g></svg>"##
    ));
    assert!(!get(&rows, "r").1.ctm_known);
}

/// 木を作るたどり方（use を展開する）で、use の中身（影の木の文脈）の要素の（id, 使う fill）を集める。
fn run_instances(svg: &str) -> Vec<(String, Used)> {
    let d = crate::doc::parse(svg.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
    let b = Budget::new(crate::error::Stage::Build, u64::MAX, u64::MAX, &Never);
    let mut out = Vec::new();
    walk_with(&d, WalkOptions { build: true }, &b, &mut |v| {
        let n = d.xml().node(v.node).unwrap();
        let id = d.xml().attr(d.input(), n, NS_NONE, b"id", &b)?.map(|x| String::from_utf8_lossy(x).to_string());
        let fill = used_paint(&d, v.node, &v.computed.fill, true, v.computed.color, &b)?;
        if let Some(id) = id
            && v.context.is_some()
        {
            out.push((id, fill));
        }
        Ok(())
    })
    .unwrap();
    out
}

/// use の中身への CSS は影の木の中で照らす（参照先は影の根の子。結合子は影の根を越えない。`:root` に当たらない。symbol は
/// symbol のまま。入れ子の use の中身は内の影の木。Chrome と同じ。照らしの `use-shadow-*`。ADR-114 (8)）。
#[test]
fn use_contents_match_in_shadow_tree() {
    const GREEN: Used = Used::Color(Color { r: 0.0, g: 128.0, b: 0.0, a: 1.0 });
    const RED: Used = Used::Color(Color { r: 255.0, g: 0.0, b: 0.0, a: 1.0 });
    let r_green = r##"<defs><rect id="r" fill="green"/></defs><use href="#r"/>"##;
    let r_red = r##"<defs><rect id="r" fill="red"/></defs><use href="#r"/>"##;
    let cases: [(&str, String, Used); 16] = [
        ("svg rect{fill:red}", r_green.to_string(), GREEN),
        ("defs > rect{fill:red}", r_green.to_string(), GREEN),
        (":root rect{fill:red}", r_green.to_string(), GREEN),
        ("#r{fill:green}", r_red.to_string(), GREEN),
        ("rect{fill:green}", r_red.to_string(), GREEN),
        (
            "rect:first-child{fill:green}",
            r##"<defs><circle r="1"/><rect id="r" fill="red"/></defs><use href="#r"/>"##.to_string(),
            GREEN,
        ),
        (
            "rect:only-child{fill:green}",
            r##"<defs><circle r="1"/><rect id="r" fill="red"/></defs><use href="#r"/>"##.to_string(),
            GREEN,
        ),
        (":not(defs) > rect{fill:green}", r_red.to_string(), RED),
        (
            "#g > rect{fill:green}",
            r##"<defs><g id="g"><rect id="r" fill="red"/></g></defs><use href="#g"/>"##.to_string(),
            GREEN,
        ),
        (
            "svg #g rect{fill:red}",
            r##"<defs><g id="g"><rect id="r" fill="green"/></g></defs><use href="#g"/>"##.to_string(),
            GREEN,
        ),
        (
            "circle + rect{fill:green}",
            r##"<defs><g id="g"><circle r="1"/><rect id="r" fill="red"/></g></defs><use href="#g"/>"##.to_string(),
            GREEN,
        ),
        (
            "svg > rect{fill:green}",
            r##"<defs><symbol id="s"><rect id="r" fill="red"/></symbol></defs><use href="#s"/>"##.to_string(),
            RED,
        ),
        (
            "symbol > rect{fill:green}",
            r##"<defs><symbol id="s"><rect id="r" fill="red"/></symbol></defs><use href="#s"/>"##.to_string(),
            GREEN,
        ),
        (
            "#g rect{fill:red}",
            r##"<defs><rect id="r" fill="green"/><g id="g"><use href="#r"/></g></defs><use href="#g"/>"##.to_string(),
            GREEN,
        ),
        (
            "[data-x] rect{fill:red}",
            r##"<defs><rect id="r" fill="green"/></defs><use href="#r" data-x="1"/>"##.to_string(),
            GREEN,
        ),
        ("use > rect{fill:red}", r_green.to_string(), GREEN),
    ];
    for (css, body, want) in cases {
        let rows = run_instances(&format!(r#"<svg {X} width="100" height="100"><style>{css}</style>{body}</svg>"#));
        let got: Vec<_> = rows.iter().filter(|r| r.0 == "r").map(|r| r.1).collect();
        assert!(!got.is_empty(), "{css}：use の中身がない");
        assert!(got.iter().all(|&g| g == want), "{css}：{got:?} ≠ {want:?}");
    }
}

/// 同じ要素でも、文書の中と use の中身で当たる規則が違う（文書の値は変えない）。`:lang` は use の側から受け継ぐ（ここでは根の
/// xml:lang が use と参照先の両方の祖先。分けた形は `shadow_tree_language_comes_from_the_use`）。
#[test]
fn shadow_tree_keeps_document_values() {
    let svg = format!(
        r##"<svg {X} xml:lang="en" width="100" height="100"><style>svg g > rect{{fill:red}} rect:first-child{{stroke:blue}}
        rect:lang(en){{opacity:0.5}}</style><g id="g"><circle r="1"/><rect id="r" fill="green"/></g><use href="#r"/></svg>"##
    );
    let rows = run(&svg);
    // 文書の中：`svg g > rect` が当たり、`:first-child` は当たらない
    assert_eq!(get(&rows, "r").2, Used::Color(Color { r: 255.0, g: 0.0, b: 0.0, a: 1.0 }));
    assert_eq!(get(&rows, "r").3, Used::None);
    let d = crate::doc::parse(svg.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
    assert!(!d.styles.shadow.is_empty());
    let b = Budget::new(crate::error::Stage::Build, u64::MAX, u64::MAX, &Never);
    let mut seen = Vec::new();
    walk_with(&d, WalkOptions { build: true }, &b, &mut |v| {
        if v.context.is_some() {
            let fill = used_paint(&d, v.node, &v.computed.fill, true, v.computed.color, &b)?;
            let stroke = used_paint(&d, v.node, &v.computed.stroke, false, v.computed.color, &b)?;
            seen.push((v.shadow != NONE, fill, stroke, v.computed.opacity));
        }
        Ok(())
    })
    .unwrap();
    // use の中身：`svg g > rect` は当たらず（属性の緑）、`:first-child` が当たる。言語は use の側（根の xml:lang）から
    assert_eq!(
        seen,
        [(
            true,
            Used::Color(Color { r: 0.0, g: 128.0, b: 0.0, a: 1.0 }),
            Used::Color(Color { r: 0.0, g: 0.0, b: 255.0, a: 1.0 }),
            0.5
        )]
    );
}

/// 影の木の `:lang()` は、影の根の主の use の側から受け継ぐ（参照先の祖先からではない。Chrome で確かめた。入れ子の use は
/// 外の影の木の中の祖先と、外の影の根の言語から。ADR-114 (8)）。
#[test]
fn shadow_tree_language_comes_from_the_use() {
    const GREEN: Used = Used::Color(Color { r: 0.0, g: 128.0, b: 0.0, a: 1.0 });
    const RED: Used = Used::Color(Color { r: 255.0, g: 0.0, b: 0.0, a: 1.0 });
    let fill_of = |css: &str, body: &str| -> Vec<Used> {
        run_instances(&format!(r#"<svg {X} width="100" height="100"><style>{css}</style>{body}</svg>"#))
            .into_iter()
            .filter(|r| r.0 == "r")
            .map(|r| r.1)
            .collect()
    };
    let body = r##"<g xml:lang="en"><defs><rect id="r" fill="red"/></defs></g><g xml:lang="fr"><use href="#r"/></g>"##;
    assert_eq!(fill_of("rect:lang(fr){fill:green}", body), [GREEN]);
    assert_eq!(fill_of("rect:lang(en){fill:green}", body), [RED]);
    // 同じ参照先を言語の違う use から：use ごとに
    let two =
        r##"<defs><rect id="r" fill="red"/></defs><use href="#r" xml:lang="fr"/><g lang="de"><use href="#r"/></g>"##;
    assert_eq!(fill_of("rect:lang(fr){fill:green}", two), [GREEN, RED]);
    assert_eq!(fill_of("rect:lang(de){fill:green}", two), [RED, GREEN]);
    // 入れ子：外の use の言語が内の use を通って届く。外の参照先の中で書いた言語はそれに勝つ
    let nested = r##"<defs><rect id="r" fill="red"/><g id="g"><use href="#r"/><g xml:lang="de"><use href="#r"/></g></g></defs>
        <use href="#g" xml:lang="fr"/>"##;
    assert_eq!(fill_of("rect:lang(fr){fill:green}", nested), [GREEN, RED]);
    assert_eq!(fill_of("rect:lang(de){fill:green}", nested), [RED, GREEN]);
}

/// 木を作るたどり方で、use の中身の要素の（id, 描く木に入るか, 使う fill）を集める。
fn run_instances_rendered(svg: &str) -> Vec<(String, bool, Used)> {
    let d = crate::doc::parse(svg.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
    let b = Budget::new(crate::error::Stage::Build, u64::MAX, u64::MAX, &Never);
    let mut out = Vec::new();
    walk_with(&d, WalkOptions { build: true }, &b, &mut |v| {
        let n = d.xml().node(v.node).unwrap();
        let id = d.xml().attr(d.input(), n, NS_NONE, b"id", &b)?.map(|x| String::from_utf8_lossy(x).to_string());
        let fill = used_paint(&d, v.node, &v.computed.fill, true, v.computed.color, &b)?;
        if let Some(id) = id {
            out.push((id, v.rendered, fill));
        }
        Ok(())
    })
    .unwrap();
    out
}

/// use の影の木から消える要素（許す要素の外とほかの名前空間）は、兄弟・子に数えず、`:empty` を変えず、switch も選ばない
/// （Chrome と同じ。単位 B の 1 回目のレビュー）。
#[test]
fn shadow_tree_drops_disallowed_elements() {
    const GREEN: Used = Used::Color(Color { r: 0.0, g: 128.0, b: 0.0, a: 1.0 });
    const RED: Used = Used::Color(Color { r: 255.0, g: 0.0, b: 0.0, a: 1.0 });
    let fill_of = |css: &str, body: &str| -> Vec<Used> {
        run_instances(&format!(r#"<svg {X} xmlns:x="urn:x" width="100" height="100"><style>{css}</style>{body}</svg>"#))
            .into_iter()
            .filter(|r| r.0 == "r")
            .map(|r| r.1)
            .collect()
    };
    let cases: [(&str, &str, Used); 6] = [
        (
            "rect:first-child{fill:green}",
            r##"<defs><g id="g"><linearGradient/><rect id="r" fill="red"/></g></defs><use href="#g"/>"##,
            GREEN,
        ),
        (
            "circle + rect{fill:green}",
            r##"<defs><g id="g"><circle r="1"/><defs/><rect id="r" fill="red"/></g></defs><use href="#g"/>"##,
            GREEN,
        ),
        (
            "rect:first-child{fill:green}",
            r##"<defs><g id="g"><style/><rect id="r" fill="red"/></g></defs><use href="#g"/>"##,
            GREEN,
        ),
        (
            "rect:first-child{fill:green}",
            r##"<defs><g id="g"><x:foo/><rect id="r" fill="red"/></g></defs><use href="#g"/>"##,
            GREEN,
        ),
        // title は残る
        (
            "rect:first-child{fill:green}",
            r##"<defs><g id="g"><title/><rect id="r" fill="red"/></g></defs><use href="#g"/>"##,
            RED,
        ),
        // 消える要素だけを持つ g は :empty
        (
            "g:empty + rect{fill:green}",
            r##"<defs><g id="g"><g><linearGradient/></g><rect id="r" fill="red"/></g></defs><use href="#g"/>"##,
            GREEN,
        ),
    ];
    for (css, body, want) in cases {
        let got = fill_of(css, body);
        assert!(!got.is_empty() && got.iter().all(|&g| g == want), "{css} {body}：{got:?} ≠ {want:?}");
    }
    // switch は影の木で消える要素を飛ばして選ぶ（文書の中の同じ switch は linearGradient を選んで何も描かない）
    let svg = format!(
        r##"<svg {X} width="100" height="100"><switch id="sw"><linearGradient/><rect id="r" fill="green"/></switch>
        <defs><switch id="sw2"><linearGradient/><rect id="r2" fill="green"/></switch></defs><use href="#sw2"/></svg>"##
    );
    let rows = run_instances_rendered(&svg);
    assert!(rows.iter().any(|r| r.0 == "r2" && r.1), "{rows:?}");
    assert!(rows.iter().filter(|r| r.0 == "r").all(|r| !r.1), "{rows:?}");
    // use の中身の、影の木から消える要素は描かない（ほかの名前空間の要素の中の rect なども）
    let svg = format!(
        r##"<svg {X} width="100" height="100"><defs><g id="g"><rect id="in" width="5" height="5"/></g></defs><use href="#g"/></svg>"##
    );
    assert!(run_instances_rendered(&svg).iter().any(|r| r.0 == "in" && r.1));
}

/// display: contents は g・use・入れ子の svg だけが箱を作らずに子を描き、計算した値は contents のまま子の `inherit` に渡り、
/// content-visibility は効かない。use の中の symbol の contents は none と同じ（Chrome と同じ。単位 B の 1 回目のレビュー）。
#[test]
fn display_contents_details() {
    let svg = format!(
        r##"<svg {X} width="100" height="100"><style>symbol{{display:contents}}</style>
        <g style="display:contents"><rect id="inh" width="5" height="5" style="display:inherit"/></g>
        <g style="display:contents;content-visibility:hidden"><rect id="cv" width="5" height="5"/></g>
        <use id="u" href="#cvr" style="display:contents;content-visibility:hidden"/><defs><rect id="cvr" width="5" height="5"/></defs>
        <defs><symbol id="s"><rect id="sr" width="5" height="5"/></symbol></defs><use href="#s"/></svg>"##
    );
    let rows = run_instances_rendered(&svg);
    let r = |id: &str| rows.iter().find(|x| x.0 == id).map(|x| x.1);
    assert_eq!(r("inh"), Some(false));
    assert_eq!(r("cv"), Some(true));
    assert_eq!(r("cvr"), Some(true));
    assert_eq!(r("sr"), None);
    assert_eq!(rows.iter().find(|x| x.0 == "s").map(|x| x.1), Some(false));
}

/// 3 次元の `transform: inherit` に 3 次元の個別の変形を重ねると、受け継いだ行列の 3 行目も効く（単位 B の 1 回目のレビュー）。
#[test]
fn inherited_3d_transform_keeps_the_third_row() {
    let rows = run(&format!(
        r##"<svg {X} width="100" height="100"><g style="transform:rotateX(60deg)">
        <rect id="r" width="10" height="10" style="transform:inherit;rotate:y 30deg"/></g></svg>"##
    ));
    let t = get(&rows, "r").1.computed.transform;
    let got = [t.a, t.b, t.c, t.d, t.e, t.f];
    let want = [0.75f64.sqrt(), 0.0, 0.5 * 0.75f64.sqrt(), 0.5, 0.0, 0.0];
    assert!(got.iter().zip(want).all(|(&a, b)| close(a, b)), "{got:?} ≠ {want:?}");
}

/// image の論理の大きさも width・height と同じ組（Chrome と同じ。単位 B の 2 回目のレビュー）。
#[test]
fn image_logical_sizes() {
    let rows = run(&format!(
        r##"<svg {X} width="100" height="100"><image id="i" width="30" height="20" style="inline-size:50px"/></svg>"##
    ));
    let g = get(&rows, "i").1.computed.geo;
    assert_eq!(g.used(crate::style::computed::G_WIDTH, Some(100.0)), Some(50.0));
    assert_eq!(g.used(crate::style::computed::G_HEIGHT, Some(100.0)), Some(20.0));
}

/// filter のプリミティブの色と色の空間の計算した値（M4 の単位 B。Chrome 158 の `getComputedStyle` と同じ）：flood-color・
/// lighting-color・flood-opacity は受け継がず、`inherit` は親の計算した値（currentColor は印のまま受け継ぎ、使う要素の color で
/// 解く）。color-interpolation-filters は受け継ぎ、初期の値は linearRGB、`auto` は sRGB と同じ扱い。壊れた値は宣言ごと捨てる。
#[test]
fn filter_colors_and_interpolation() {
    use crate::style::computed::FeColors;
    let rows = run(&format!(
        r##"<svg {X} width="100" height="100"><g id="g" style="color: red; flood-color: currentcolor; lighting-color: currentcolor; flood-opacity: 0.3; color-interpolation-filters: sRGB">
        <rect id="a" style="color: blue; flood-color: inherit; flood-opacity: inherit"/>
        <rect id="b" style="color: blue"/>
        <rect id="c" style="color: lime; lighting-color: inherit; color-interpolation-filters: LINEARRGB"/>
        <rect id="d" flood-color="#0f08" flood-opacity="150%" lighting-color="transparent" color-interpolation-filters="auto"/>
        <rect id="e" style="flood-color: green; flood-color: nope; flood-opacity: 2; lighting-color: red; lighting-color: initial"/>
        <rect id="f" flood-opacity="-1" color-interpolation-filters="nope"/>
        <rect id="i" style="color-interpolation-filters: initial; flood-color: inherit"/>
        <rect id="j" style="color-interpolation-filters: unset; flood-color: unset; flood-opacity: unset"/></g>
        <rect id="h"/></svg>"##
    ));
    let fe = |id: &str| get(&rows, id).1.computed.fe;
    let color = |id: &str| get(&rows, id).1.computed.color;
    let rgb = |c: Color| (c.r, c.g, c.b, c.a);
    // inherit は親の currentColor の印を受け、自分の color で解く
    let a = fe("a");
    assert_eq!(rgb(a.used_flood(color("a"))), (0.0, 0.0, 255.0, 1.0));
    assert_eq!(a.flood_opacity, 0.3);
    // 受け継がない（初期の値）
    assert_eq!(fe("b"), FeColors::INITIAL);
    assert_eq!(rgb(fe("b").used_lighting(color("b"))), (255.0, 255.0, 255.0, 1.0));
    assert_eq!(rgb(fe("c").used_lighting(color("c"))), (0.0, 255.0, 0.0, 1.0));
    let d = fe("d");
    assert_eq!(rgb(d.used_flood(color("d"))), (0.0, 255.0, 0.0, 136.0 / 255.0));
    assert_eq!(d.flood_opacity, 1.0);
    assert_eq!(rgb(d.used_lighting(color("d"))), (0.0, 0.0, 0.0, 0.0));
    // 壊れた値は宣言ごと捨てる（前の宣言が勝つ）。initial は初期の値
    let e = fe("e");
    assert_eq!(rgb(e.used_flood(color("e"))), (0.0, 128.0, 0.0, 1.0));
    assert_eq!(e.flood_opacity, 1.0);
    assert_eq!(rgb(e.used_lighting(color("e"))), (255.0, 255.0, 255.0, 1.0));
    assert_eq!(fe("f").flood_opacity, 0.0);
    // color-interpolation-filters は受け継ぐ（g の sRGB）。初期の値は linearRGB
    let linear = |id: &str| get(&rows, id).1.computed.line.filters_linear;
    assert_eq!((linear("g"), linear("a"), linear("c"), linear("d"), linear("f"), linear("h")), (0, 0, 1, 0, 0, 1));
    // 全体の言葉：initial は linearRGB、unset は受け継ぐので親の sRGB。flood-color・flood-opacity の unset は初期の値
    // （受け継がない）。inherit は親の currentColor の印を受け、自分の color（受け継いだ赤）で解く（Chrome と同じ）
    assert_eq!((linear("i"), linear("j")), (1, 0));
    assert_eq!(fe("j"), FeColors::INITIAL);
    assert_eq!(rgb(fe("i").used_flood(color("i"))), (255.0, 0.0, 0.0, 1.0));
}

/// 文字の大きさの言葉：既定が 9〜16 なら Chrome の表、ほかは CSS Fonts 4 の倍率。
#[test]
fn font_size_keywords() {
    let words =
        ["xx-small", "x-small", "small", "medium", "large", "x-large", "xx-large", "xxx-large", "-webkit-xxx-large"];
    for (default, want) in [
        (12.0, [9.0, 9.0, 10.0, 12.0, 14.0, 18.0, 24.0, 36.0]),
        (16.0, [9.0, 10.0, 13.0, 16.0, 18.0, 24.0, 32.0, 48.0]),
        (9.0, [9.0, 9.0, 9.0, 9.0, 11.0, 14.0, 18.0, 27.0]),
        (10.0, [9.0, 9.0, 9.0, 10.0, 12.0, 15.0, 20.0, 30.0]),
        (11.0, [9.0, 9.0, 10.0, 11.0, 13.0, 17.0, 22.0, 33.0]),
        (13.0, [9.0, 10.0, 12.0, 13.0, 16.0, 20.0, 26.0, 39.0]),
        (14.0, [9.0, 10.0, 12.0, 14.0, 17.0, 21.0, 28.0, 42.0]),
        (15.0, [9.0, 10.0, 13.0, 15.0, 18.0, 23.0, 30.0, 45.0]),
        (20.0, [12.0, 15.0, 160.0 / 9.0, 20.0, 24.0, 30.0, 40.0, 60.0]),
        (12.5, [7.5, 9.375, 100.0 / 9.0, 12.5, 15.0, 18.75, 25.0, 37.5]),
    ] {
        let rects: String = words.iter().map(|w| format!("<rect font-size=\"{w}\"/>")).collect();
        let svg = format!("<svg {X} width=\"10\" height=\"10\" font-size=\"50\">{rects}</svg>");
        let style = crate::style::StyleDefaults { font_size: default, ..crate::style::StyleDefaults::USVG };
        let opts = ParseOptions { style, ..ParseOptions::DEFAULT };
        let d = crate::doc::parse(svg.as_bytes(), &opts, &Never).unwrap();
        let b = Budget::new(crate::error::Stage::Build, u64::MAX, u64::MAX, &Never);
        let mut got = Vec::new();
        walk(&d, &b, &mut |v| {
            got.push(v.computed.font_size);
            Ok(())
        })
        .unwrap();
        let got: Vec<f64> = got.into_iter().filter(|&x| x != 50.0).collect();
        assert_eq!((got.len(), got[8]), (9, got[7]));
        assert!(got.iter().zip(want).all(|(&a, b)| close(a, b)), "{default}：{got:?}");
    }
}

/// `vi`・`vb` は要素の書字の向きで読む：線の様式の長さと、たどる段が読む属性。
#[test]
fn inline_units_in_strokes_and_attributes() {
    let rows = run(&format!(
        "<svg {X} width=\"200\" height=\"100\"><rect id=\"h\" style=\"stroke-dashoffset:10vi\"/>\
         <g writing-mode=\"vertical-rl\"><rect id=\"v\" style=\"stroke-dashoffset:10vi\"/>\
         <rect id=\"i\" style=\"writing-mode:initial;stroke-dashoffset:10vi\"/>\
         <svg x=\"10vi\" y=\"10vb\" width=\"50\" height=\"50\"><rect id=\"n\"/></svg></g></svg>"
    ));
    let offset = |id: &str| get(&rows, id).1.computed.line.dash_offset;
    assert!(offset("h").value != offset("v").value || offset("h").unit != offset("v").unit);
    assert_eq!(offset("h"), offset("i"));
    ctm_is(get(&rows, "n"), [1.0, 0.0, 0.0, 1.0, 10.0, 20.0]);
}
