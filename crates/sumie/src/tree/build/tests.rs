#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::indexing_slicing,
    clippy::float_cmp,
    clippy::unwrap_used,
    clippy::panic,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss
)]

use crate::cancel::Never;
use crate::doc::Watch;
use crate::error::{Error, Feature, Later};
use crate::style::ParseOptions;
use crate::tree::{HAS_FILL, HAS_STROKE, Tree};

fn svg(body: &str) -> String {
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" width=\"100\" height=\"100\">{body}</svg>"
    )
}

/// 読んで木を作る（見積もり ≥ 実際と、1 回の払いが中止の間隔の内を確かめる）。
fn build(src: &str) -> Result<Tree, Error> {
    let d = crate::doc::parse(src.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
    let est = d.estimate_build_watch(&crate::Resources::NONE, &Never, &mut Watch::default());
    let mut w = Watch::default();
    let r = d.build_watch(&crate::Resources::NONE, &Never, &mut w);
    if let (Ok(e), Ok(_)) = (&est, &r) {
        assert!(w.work <= e.work, "手間の見積もり {} < 実際 {}: {src}", e.work, w.work);
        assert!(w.peak <= e.peak_bytes, "確保の見積もり {} < 実際 {}: {src}", e.peak_bytes, w.peak);
        assert!(w.max_spend < crate::budget::CANCEL_INTERVAL);
        assert!(!w.over_released);
        let t = r.as_ref().unwrap();
        assert!(t.held_bytes() <= e.result_bytes, "結果の見積もり {} < 実際 {}", e.result_bytes, t.held_bytes());
        // 見積もりの上限で作っても同じ
        let t2 = d.build(&crate::Resources::NONE, &Never).unwrap();
        assert_eq!(t2.nodes.as_slice(), t.nodes.as_slice());
    }
    match (est, r) {
        (Err(e), _) => Err(e),
        (Ok(_), r) => r,
    }
}

/// 木を作れて、CSS の箱のプロパティを描かずに無視した警告がある（ADR-113 (2)）。
fn box_warned(r: &Result<Tree, Error>) -> bool {
    matches!(r, Ok(t) if t.report().warnings().any(|w| w.kind == crate::report::WarningKind::IgnoredProperty))
}

/// 木を作れて、その警告がない。
fn box_plain(r: &Result<Tree, Error>) -> bool {
    matches!(r, Ok(t) if !t.report().warnings().any(|w| w.kind == crate::report::WarningKind::IgnoredProperty))
}

/// 描いた木が影（feDropShadow・drop-shadow()）を持つか。
fn shadows(src: &str) -> bool {
    let t = build(&svg(src)).unwrap();
    t.prims.as_slice().iter().any(|p| p.kind == crate::tree::filter::P_DROP_SHADOW)
}

fn not_yet(src: &str) -> Later {
    match build(&svg(src)) {
        Err(Error::Unsupported(u)) => match u.feature {
            Feature::NotYet(l) => l,
            f => panic!("{f:?}"),
        },
        r => panic!("{:?}", r.map(|t| t.nodes.len())),
    }
}

#[test]
fn shapes_make_nodes() {
    let t = build(&svg("<rect x=\"10\" y=\"20\" width=\"30\" height=\"40\" fill=\"#ff0000\"/>\
         <circle cx=\"50\" cy=\"50\" r=\"10%\" fill=\"none\" stroke=\"blue\" stroke-width=\"2\"/>\
         <ellipse cx=\"5\" cy=\"5\" rx=\"3\" fill=\"lime\"/>\
         <line x1=\"0\" y1=\"0\" x2=\"10\" y2=\"10\" stroke=\"black\"/>\
         <line x1=\"0\" y1=\"0\" x2=\"10\" y2=\"10\"/>\
         <polygon points=\"0,0 10,0 10,10\" fill-opacity=\"0.5\"/>\
         <polyline points=\"0,0 10,0 10,10,\" fill=\"none\" stroke=\"red\"/>\
         <path d=\"M0 0 L5 5\" stroke=\"red\"/>\
         <path style=\"d: path('M 1 1 L 2 2')\" stroke=\"red\"/>\
         <rect width=\"0\" height=\"5\"/>"))
    .unwrap();
    let n = t.nodes.as_slice();
    // 塗りも線もない line・大きさ 0 の rect は節にならない
    assert_eq!(n.len(), 8);
    assert_eq!(n[0].fill, [255.0, 0.0, 0.0, 1.0]);
    assert_eq!(n[0].flags & (HAS_FILL | HAS_STROKE), HAS_FILL);
    let b = n[0].bounds;
    assert_eq!((b.x0, b.y0, b.x1, b.y1), (10.0, 20.0, 40.0, 60.0));
    // r の % は対角を √2 で割ったもの（100 × 100 なら 100）
    let b = n[1].bounds;
    assert!((b.x1 - 60.0).abs() < 1e-9 && (b.x0 - 40.0).abs() < 1e-9, "{b:?}");
    assert_eq!(n[1].flags & (HAS_FILL | HAS_STROKE), HAS_STROKE);
    // ellipse の ry の auto は rx
    let b = n[2].bounds;
    assert!((b.y1 - 8.0).abs() < 1e-9, "{b:?}");
    assert_eq!(n[4].fill[3], 0.5);
    assert_eq!(t.size().width, 100.0);
}

#[test]
fn use_shares_geometry() {
    let t = build(&svg("<defs><path id=\"p\" d=\"M0 0 L10 0 L10 10 Z\"/></defs>\
         <use href=\"#p\" x=\"5\"/><use xlink:href=\"#p\" x=\"20\" fill=\"red\"/>\
         <style>.d { stroke-dasharray: 5 3; stroke: black }</style>\
         <rect class=\"d\" width=\"5\" height=\"5\"/><rect class=\"d\" width=\"6\" height=\"6\"/>"))
    .unwrap();
    let n = t.nodes.as_slice();
    assert_eq!(n.len(), 4);
    assert_eq!(n[0].verbs, n[1].verbs);
    assert_eq!(n[0].transform.e, 5.0);
    assert_eq!(n[1].transform.e, 20.0);
    // use の塗りを中身が受け継ぐ
    assert_eq!(n[1].fill, [255.0, 0.0, 0.0, 1.0]);
    // 同じ規則の破線は 1 度だけ
    assert_eq!(n[2].dashes, n[3].dashes);
    assert_eq!(t.dashes.len(), 2);
}

#[test]
fn context_paint_in_use() {
    let t = build(&svg(
        "<defs><rect id=\"r\" width=\"5\" height=\"5\" fill=\"context-stroke\" stroke=\"context-fill\"/></defs>\
         <use href=\"#r\" fill=\"blue\" stroke=\"red\"/><rect width=\"5\" height=\"5\" fill=\"context-fill\"/>",
    ))
    .unwrap();
    let n = t.nodes.as_slice();
    // use の外の context-fill は none
    assert_eq!(n.len(), 1);
    assert_eq!(n[0].fill, [255.0, 0.0, 0.0, 1.0]);
    assert_eq!(n[0].stroke, [0.0, 0.0, 255.0, 1.0]);
}

#[test]
fn not_yet_features() {
    // グラデーションは描く（M3 の C3。ADR-142）。linearRGB の mask の中身のグラデーションはまだ描かない
    assert!(build(&svg("<linearGradient id=\"g\"/><rect width=\"5\" height=\"5\" fill=\"url(#g)\"/>")).is_ok());
    assert_eq!(
        not_yet(
            "<linearGradient id=\"g\"><stop/></linearGradient><mask id=\"m\" color-interpolation=\"linearRGB\"><rect width=\"5\" height=\"5\" fill=\"url(#g)\"/></mask><rect width=\"5\" height=\"5\" mask=\"url(#m)\"/>"
        ),
        Later::Gradient
    );
    // pattern は木を作る（中身のない pattern は代わりの色。C4）
    build(&svg("<pattern id=\"g\"/><rect width=\"5\" height=\"5\" stroke=\"url(#g)\"/>")).unwrap();
    // url の clip-path は描く（M3 の C2。ADR-123）
    assert!(
        build(&svg(
            "<clipPath id=\"c\"><rect width=\"1\" height=\"1\"/></clipPath><rect width=\"5\" height=\"5\" clip-path=\"url(#c)\"/>"
        ))
        .is_ok()
    );
    // CSS の基本の形は描く（C2b。ADR-130）。まだ読まない形（polygon の round・shape()）と、clipPath の中身の形は断る
    assert_eq!(
        not_yet("<rect width=\"5\" height=\"5\" style=\"clip-path: polygon(round 1px, 0 0, 5px 0, 5px 5px)\"/>"),
        Later::Clip
    );
    assert_eq!(
        not_yet("<rect width=\"5\" height=\"5\" style=\"clip-path: shape(from 0 0, line to 5px 5px)\"/>"),
        Later::Clip
    );
    assert_eq!(
        not_yet(
            "<clipPath id=\"c\"><rect width=\"5\" height=\"5\" style=\"clip-path: circle(5px)\"/></clipPath><rect width=\"5\" height=\"5\" clip-path=\"url(#c)\"/>"
        ),
        Later::Clip
    );
    assert_eq!(not_yet("<rect width=\"5\" height=\"5\" style=\"-webkit-clip-path: circle(5px)\"/>"), Later::Clip);
    assert!(build(&svg("<rect width=\"5\" height=\"5\" style=\"clip-path: circle(5px)\"/>")).is_ok());
    // CSS の blur() は描く（M4 の単位 D2）。色の関数も描く（単位 E1a）。drop-shadow() も描く（単位 E1b）
    assert!(build(&svg("<rect width=\"5\" height=\"5\" style=\"filter: blur(2px)\"/>")).is_ok());
    assert!(build(&svg("<rect width=\"5\" height=\"5\" style=\"filter: sepia(1)\"/>")).is_ok());
    assert!(shadows("<rect width=\"5\" height=\"5\" style=\"filter: drop-shadow(1px 1px)\"/>"));
    // filter の関数の壊れた引数は宣言ごと捨て、前の宣言が勝つ。`-webkit-filter` は filter の別名で、勝ち負けも同じ（Chrome と
    // 同じ。M4 の単位 B）
    let r = "<rect width=\"5\" height=\"5\" style=\"";
    for css in [
        "filter: none; filter: blur(-1px)",
        "filter: none; filter: drop-shadow(1px)",
        "-webkit-filter: blur(1px); filter: none",
    ] {
        assert!(!shadows(&format!("{r}{css}\"/>")), "{css}");
    }
    for css in [
        "filter: drop-shadow(1px 1px); filter: blur(-1px)",
        "filter: none; -webkit-filter: drop-shadow(1px 1px)",
        "-webkit-filter: drop-shadow(1px 1px)",
    ] {
        assert!(shadows(&format!("{r}{css}\"/>")), "{css}");
    }
    // 属性の filter は drop-shadow の長さだけ単位のない数を受ける（壊れた値なら filter なし）
    assert!(build(&svg("<rect width=\"5\" height=\"5\" filter=\"blur(2)\"/>")).is_ok());
    assert!(shadows("<rect width=\"5\" height=\"5\" filter=\"drop-shadow(1 2)\"/>"));
    // marker は描く（M3 の C5）
    assert!(build(&svg("<marker id=\"m\"/><path d=\"M0 0 L5 5\" stroke=\"red\" marker-end=\"url(#m)\"/>")).is_ok());
    // marker の中身のまだ描かない要素は、使われたら断る。使われない中身（clipPath の子・visibility: hidden・
    // strokeWidth の倍率 0・表示の領域が空）では断らない（C5 の 1 回目のレビュー）。filter は marker の
    // 要素にも中身にも描く（M4 の単位 D2b2）
    let p = "<path d=\"M10 10 L50 10\" stroke=\"black\" marker-start=\"url(#m)\"";
    let drawn = "<filter id=\"f\"><feFlood flood-color=\"red\"/></filter>";
    assert!(
        build(&svg(&format!(
            "{drawn}<marker id=\"m\" filter=\"url(#f)\"><rect width=\"3\" height=\"3\"/></marker>{p}/>"
        )))
        .is_ok()
    );
    assert!(
        build(&svg(&format!(
            "{drawn}<marker id=\"m\"><rect width=\"3\" height=\"3\" filter=\"url(#f)\"/></marker>{p}/>"
        )))
        .is_ok()
    );
    let later = "<rect width=\"3\" height=\"3\" style=\"offset-path: path('M0 0 L12 12')\"/>";
    let inner = format!("<marker id=\"m\">{later}</marker>");
    assert_eq!(not_yet(&format!("{inner}{p}/>")), Later::CssTransform);
    for user in [
        format!("<clipPath id=\"c\">{p}/></clipPath><rect width=\"5\" height=\"5\" clip-path=\"url(#c)\"/>"),
        format!("{p} visibility=\"hidden\"/>"),
        format!("{p} stroke-width=\"0\"/>"),
    ] {
        assert!(build(&svg(&format!("{inner}{user}"))).is_ok(), "{user}");
    }
    let empty = format!("<marker id=\"m\" markerWidth=\"0\">{later}</marker>");
    assert!(build(&svg(&format!("{empty}{p}/>"))).is_ok());
    // 入れ子の svg は表示の領域で切る（C6）
    let p = pixel_at(&svg("<svg width=\"5\" height=\"5\"><rect width=\"9\" height=\"9\"/></svg>"));
    assert_eq!((p(2, 2), p(7, 7)), ([0, 0, 0, 255], [0, 0, 0, 0]));
    // 正しくない参照は効かない（そのまま描く）・overflow: visible の入れ子の svg は切らない
    let t = build(&svg("<rect width=\"5\" height=\"5\" clip-path=\"url(#none)\" fill=\"url(#none) red\"/>\
         <svg width=\"5\" height=\"5\" overflow=\"visible\"><rect width=\"9\" height=\"9\"/></svg>\
         <rect width=\"5\" height=\"5\" fill=\"url(#none)\"/>"))
    .unwrap();
    assert_eq!(t.nodes.len(), 2);
    assert_eq!(t.nodes.as_slice()[0].fill, [255.0, 0.0, 0.0, 1.0]);
}

#[test]
fn content_size() {
    let doc = |body: &str| format!("<svg xmlns=\"http://www.w3.org/2000/svg\">{body}</svg>");
    let t = build(&doc("<rect x=\"10\" y=\"10\" width=\"30\" height=\"20\" visibility=\"hidden\"/>\
        <rect width=\"500\" height=\"500\" display=\"none\"/>"))
    .unwrap();
    assert_eq!((t.size().width, t.size().height), (40.0, 30.0));
    assert_eq!(t.nodes.len(), 0);
    let t = build(&doc("")).unwrap();
    assert_eq!((t.size().width, t.size().height), (100.0, 100.0));
    // 右か下が 0 以下なら 100 × 100（resvg と同じ。ADR-113 (3)）
    let t = build(&doc("<rect x=\"-10\" y=\"-10\" width=\"5\" height=\"5\"/>")).unwrap();
    assert_eq!((t.size().width, t.size().height), (100.0, 100.0));
    let t = build(&doc("<rect x=\"-10\" y=\"10\" width=\"5\" height=\"5\"/>")).unwrap();
    assert_eq!((t.size().width, t.size().height), (100.0, 100.0));
    let t =
        build(&doc("<rect x=\"-10\" y=\"10\" width=\"5\" height=\"5\"/><rect width=\"1\" height=\"30\"/>")).unwrap();
    assert_eq!((t.size().width, t.size().height), (1.0, 30.0));
    // 描かない移動の点は大きさに入れない（続く移動・区間のないパス）。末尾の移動は入れる（resvg と同じ。単位 3 の 2 回目の
    // レビュー）
    let rect = "<rect width=\"10\" height=\"10\"/>";
    for (d, side) in [("M200 200", 10.0), ("M300 300 M0 0 L10 10", 10.0), ("M0 0 L10 10 M300 300", 300.0)] {
        let t = build(&doc(&format!("<path d=\"{d}\" stroke=\"black\"/>{rect}"))).unwrap();
        assert_eq!((t.size().width, t.size().height), (side, side), "{d}");
    }
    // 大きさを中身で決める文書の % は 100 × 100 で解く（usvg の既定の大きさ。resvg・Chrome と同じ絵。ADR-99 (1)）
    let t = build(&doc(
        "<rect width=\"40%\" height=\"40%\" fill=\"lime\"/><rect width=\"10\" height=\"10\" fill=\"blue\"/>",
    ))
    .unwrap();
    assert_eq!((t.size().width, t.size().height), (40.0, 40.0));
    let t = build(&doc("<circle cx=\"20\" cy=\"20\" r=\"10%\"/><rect width=\"5\" height=\"5\"/>")).unwrap();
    assert_eq!((t.size().width, t.size().height), (30.0, 30.0));
    let t = build(&doc("<rect x=\"50%\" width=\"10\" height=\"10\"/>")).unwrap();
    assert_eq!((t.size().width, t.size().height), (60.0, 10.0));
    // 大きさを中身で決める文書の根の変形の原点は (0, 0)（usvg と同じ大きさ。ADR-101）
    let root = |attrs: &str, body: &str| format!("<svg xmlns=\"http://www.w3.org/2000/svg\" {attrs}>{body}</svg>");
    let t = build(&root("transform=\"scale(2)\"", "<rect width=\"10\" height=\"10\"/>")).unwrap();
    assert_eq!((t.size().width, t.size().height), (20.0, 20.0));
    let t = build(&root("transform=\"scale(2)\"", "<rect width=\"80\" height=\"60\"/>")).unwrap();
    assert_eq!((t.size().width, t.size().height), (160.0, 120.0));
    // 線の太さと破線の % も 100 × 100 で解く（対角 / √2 = 100）
    let a = alpha_at(&root(
        "",
        "<rect width=\"200\" height=\"100\" fill=\"none\"/><path d=\"M0 50 H100\" stroke=\"black\" stroke-width=\"10%\" stroke-dasharray=\"20% 20%\"/>",
    ));
    assert_eq!((a(10, 50), a(10, 56), a(30, 50)), (255, 0, 0));
}

#[test]
fn use_cycles_draw_once() {
    // 取り除いた参照の先は 1 段だけ描き直す（ADR-86 (1)）。終わること・見積もりが足りること
    let t = build(&svg("<g id=\"a\"><rect width=\"1\" height=\"1\"/><use href=\"#b\"/></g>\
         <g id=\"b\"><rect width=\"2\" height=\"2\"/><use href=\"#a\"/></g>\
         <use id=\"s\" href=\"#s\"/>"))
    .unwrap();
    // a：rect・(b の rect)、b：rect・(a の rect)
    assert_eq!(t.nodes.len(), 4);
    // 4 つの輪（前の例の 1 段の描き直しの中で、また取り除いた参照に当たる）
    let t = build(&svg("<g id=\"p1\"><use href=\"#p4\"/><rect width=\"1\" height=\"1\"/></g>\
         <g id=\"p2\"><use href=\"#p3\"/></g><g id=\"p3\"><use href=\"#p1\"/></g>\
         <g id=\"p4\"><use href=\"#p2\"/></g>"))
    .unwrap();
    assert!(!t.nodes.is_empty());
}

/// 種つきの乱数の文書（g・use・図形・規則・属性の組み合わせ）で、見積もり ≥ 実際（手間・確保・結果）を確かめる。
#[test]
fn estimate_covers_random_documents() {
    let mut r = Rng(0x5eed_b011d);
    let (mut parsed, mut built) = (0, 0);
    let (mut ratio_w, mut ratio_b, mut min_w) = (0.0f64, 0.0f64, 1.0f64);
    for _ in 0..300 {
        let src = random_doc(&mut r);
        let Ok(d) = crate::doc::parse(src.as_bytes(), &ParseOptions::DEFAULT, &Never) else { continue };
        parsed += 1;
        let r = build(&src);
        if r.is_ok() {
            built += 1;
            let e = d.estimate_build_watch(&crate::Resources::NONE, &Never, &mut Watch::default()).unwrap();
            let mut w = Watch::default();
            d.build_watch(&crate::Resources::NONE, &Never, &mut w).unwrap();
            ratio_w = ratio_w.max(w.work as f64 / e.work as f64);
            ratio_b = ratio_b.max(w.peak as f64 / e.peak_bytes as f64);
            min_w = min_w.min(w.work as f64 / e.work as f64);
        }
    }
    eprintln!("parsed {parsed} built {built} work max {ratio_w:.3} min {min_w:.3} bytes max {ratio_b:.3}");
    assert!(parsed >= 150 && built >= 50, "{parsed} {built}");
}

/// 種つきの xorshift。
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn i(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// 大きな文書（パス・図形・use・規則）で、見積もりが実際を下回らず、大きく離れないこと（手間の比を表に出す）。
#[test]
fn estimate_is_tight_on_large_documents() {
    let mut cases = Vec::new();
    let mut a = String::new();
    for i in 0..3000 {
        a.push_str(&format!(
            "<path d=\"M{i} 0 C {i} 10 20 30 40 50 L 60 70 Q 80 90 100 0 A 5 5 0 0 1 10 10 Z\" fill=\"#123456\" stroke=\"red\"/>"
        ));
    }
    cases.push(("paths", svg(&a)));
    let mut b = String::from("<style>.c{fill:blue;stroke:black;stroke-width:2}</style>");
    for i in 0..3000 {
        b.push_str(&format!("<rect class=\"c\" x=\"{i}\" y=\"3\" width=\"10\" height=\"20\" rx=\"2\"/>"));
    }
    cases.push(("rects", svg(&b)));
    let mut c = String::from("<defs><g id=\"icon\"><path d=\"M0 0 L10 0 L10 10 Z\"/><circle r=\"3\"/></g></defs>");
    for i in 0..3000 {
        c.push_str(&format!("<use href=\"#icon\" x=\"{i}\" fill=\"green\"/>"));
    }
    cases.push(("uses", svg(&c)));
    for (name, src) in &cases {
        let d = crate::doc::parse(src.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
        let e = d.estimate_build_watch(&crate::Resources::NONE, &Never, &mut Watch::default()).unwrap();
        let mut w = Watch::default();
        let t = d.build_watch(&crate::Resources::NONE, &Never, &mut w).unwrap();
        let rw = w.work as f64 / e.work as f64;
        let rb = w.peak as f64 / e.peak_bytes as f64;
        let rr = t.held_bytes() as f64 / e.result_bytes as f64;
        eprintln!(
            "{name}: work {} / {} = {rw:.3}  peak {} / {} = {rb:.3}  result {rr:.3}",
            w.work, e.work, w.peak, e.peak_bytes
        );
        assert!(rw <= 1.0 && rb <= 1.0 && rr <= 1.0);
    }
}

/// 読む段の見積もりが使う節の大きさが、木の型と同じ。
#[test]
fn node_size_matches_the_estimate() {
    assert_eq!(size_of::<crate::tree::PathNode>() as u64, crate::doc::weights::PATH_NODE_BYTES);
}

/// 読む → 木 → 計画 → 描く（倍率 1）。画素の α を返す口。
fn alpha_at(src: &str) -> impl Fn(u32, u32) -> u8 + use<> {
    use crate::pixmap::PixmapMut;
    use crate::plan::RenderOptions;
    let t = build(src).unwrap();
    let plan = t.plan(&RenderOptions::DEFAULT, &Never).unwrap();
    let (w, h) = (plan.pixel_size().width, plan.pixel_size().height);
    let mut px = vec![0u8; (w * h * 4) as usize];
    plan.render(&mut PixmapMut::new(&mut px, w, h, (w * 4) as usize).unwrap(), &Never).unwrap();
    move |x, y| px[((y * w + x) * 4 + 3) as usize]
}

/// pathLength="0" の破線は実線・non-scaling と pathLength は要素の座標系の長さで割って画面の長さで描く（Chrome と同じ。
/// `tests/svg/m2-probe/` の pathlength-zero・nonscaling-pathlength。ADR-95）。
#[test]
fn path_length_follows_chrome() {
    let a = alpha_at(&svg(
        "<path d=\"M10 50 H90\" pathLength=\"0\" stroke-dasharray=\"10 10\" stroke=\"green\" stroke-width=\"10\"/>",
    ));
    assert_eq!(a(25, 50), 255);
    let a =
        alpha_at(&svg("<g transform=\"scale(2)\"><path d=\"M0 10 H40\" pathLength=\"10\" stroke-dasharray=\"5 5\" \
         vector-effect=\"non-scaling-stroke\" fill=\"none\" stroke=\"green\" stroke-width=\"6\"/></g>"));
    assert_eq!((a(10, 20), a(30, 20), a(50, 20)), (255, 0, 255));
}

/// use の中の symbol は子を描き（overflow が見えるもの）、use の x・y は CSS のプロパティとしても読む（ADR-84 (6)）。
#[test]
fn symbol_children_and_use_css_position() {
    let t = build(&svg(
        "<symbol id=\"s\" overflow=\"visible\"><rect x=\"20\" y=\"20\" width=\"10\" height=\"10\" fill=\"green\"/></symbol>\
         <use href=\"#s\" width=\"100\" height=\"100\"/>\
         <defs><rect id=\"r\" width=\"5\" height=\"5\"/></defs><use href=\"#r\" style=\"x: 7px; y: 10%\"/>",
    ))
    .unwrap();
    let n = t.nodes.as_slice();
    assert_eq!(n.len(), 2);
    assert_eq!(n[0].bounds.x0, 20.0);
    assert_eq!((n[1].transform.e, n[1].transform.f), (7.0, 10.0));
}

/// 乱数の文書（g・use・図形・規則・属性の組み合わせ）。
fn random_doc(r: &mut Rng) -> String {
    let big = r.i(4) == 0;
    let n = 1 + r.i(if big { 400 } else { 30 }) as usize;
    let mut body = String::from(
        "<style>.a{fill:red;stroke:blue;stroke-dasharray:1 2 3} .b{d:path('M0 0 L3 3 Q 5 5 6 0 Z')}</style>",
    );
    let mut open = 0;
    for i in 0..n {
        let id = format!("e{i}");
        let tgt = format!("e{}", r.i(n as u64));
        let k = r.i(9);
        let s = match k {
            0 => {
                open += 1;
                format!("<g id=\"{id}\" transform=\"translate(1 2)\">")
            }
            1 if open > 0 => {
                open -= 1;
                "</g>".to_string()
            }
            1 => String::new(),
            2 => format!("<use id=\"{id}\" href=\"#{tgt}\" x=\"3\"/>"),
            3 => format!("<rect id=\"{id}\" class=\"a\" width=\"{}\" height=\"5%\" rx=\"1em\"/>", r.i(50)),
            4 => format!("<path id=\"{id}\" class=\"b\" stroke=\"black\"/>"),
            5 => format!(
                "<path id=\"{id}\" d=\"M0 0 C 1 2 3 4 5 6 A 3 4 10 1 1 9 9 z m 1 1 h 3\" fill=\"url(#none) green\"/>"
            ),
            6 => format!("<polygon id=\"{id}\" points=\"0 0 5 5 9 0 3 3\" stroke=\"red\" stroke-width=\"2\"/>"),
            7 => format!("<defs><circle id=\"{id}\" r=\"3\" fill=\"context-stroke\"/></defs>"),
            _ => format!("<symbol id=\"{id}\" overflow=\"visible\"><ellipse rx=\"2\" ry=\"3\"/></symbol>"),
        };
        body.push_str(&s);
    }
    for _ in 0..open {
        body.push_str("</g>");
    }
    svg(&body)
}

/// 乱数の文書で、描く段までの確かめ（`fuzzing::render_ops`：形の約束・範囲の一致・同じ画素）を通す。
#[test]
fn render_ops_on_random_documents() {
    let mut r = Rng(0x5eed_4e4d);
    let mut drawn = 0;
    for _ in 0..200 {
        let src = random_doc(&mut r);
        let mut data = vec![(r.i(4)) as u8, r.i(256) as u8, r.i(256) as u8, r.i(256) as u8];
        data.extend_from_slice(src.as_bytes());
        assert_eq!(crate::fuzzing::render_ops(&data).check, crate::fuzzing::Check::Ok, "{src}");
        let d = crate::doc::parse(src.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
        drawn += usize::from(d.build(&crate::Resources::NONE, &Never).is_ok());
    }
    assert!(drawn > 150, "{drawn}");
}

/// use で指した svg にも use の width・height が勝ち、switch に選ばれない子も use で指せば描く。外接矩形の要る
/// transform-box の変形は描かずに断る（単位 3 のレビュー）。
#[test]
fn walk_follows_use_context() {
    let t = build(&svg(
        "<defs><svg id=\"s\" viewBox=\"0 0 10 10\" overflow=\"visible\"><rect width=\"10\" height=\"10\" fill=\"red\"/></svg></defs>\
         <use href=\"#s\" width=\"50\" height=\"50\"/>\
         <switch><rect width=\"1\" height=\"1\" fill=\"blue\"/><rect id=\"b\" x=\"20\" width=\"10\" height=\"10\" fill=\"red\"/></switch>\
         <use href=\"#b\" y=\"30\"/>",
    ))
    .unwrap();
    let n = t.nodes.as_slice();
    assert_eq!(n.len(), 3);
    assert_eq!(n[0].bounds.x1, 50.0);
    assert_eq!((n[2].bounds.x0, n[2].bounds.y0), (20.0, 30.0));
    // transform-box が view-box でない図形は自分の外接矩形で解く（中心で 90° 回すと同じ箱。C6）。入れ物はまだ描かない
    let t = build(&svg(
        "<rect x=\"10\" y=\"10\" width=\"20\" height=\"20\" style=\"transform-box: fill-box; transform-origin: center; transform: rotate(90deg)\"/>",
    ))
    .unwrap();
    let b = t.nodes.as_slice()[0].bounds;
    assert!((b.x0 - 10.0).abs() < 1e-9 && (b.y0 - 10.0).abs() < 1e-9 && (b.x1 - 30.0).abs() < 1e-9, "{b:?}");
    assert_eq!(
        not_yet(
            "<g style=\"transform-box: fill-box; transform-origin: center; transform: rotate(90deg)\"><rect x=\"10\" y=\"10\" width=\"20\" height=\"20\"/></g>"
        ),
        Later::TransformBox
    );
}

/// 見積もり ≥ 実際：use で展開した長い破線・escape で書いた url の塗り・規則で共有する長い宣言（単位 3 のレビューの再現）。
#[test]
fn adversarial_estimates_hold() {
    let long_dash: String = (0..3000).map(|_| "5 5 ").collect();
    let mut a = format!("<path id=\"p\" d=\"M0 0 L10 10\" stroke=\"red\" stroke-dasharray=\"{long_dash}\"/>");
    for _ in 0..300 {
        a.push_str("<use href=\"#p\"/>");
    }
    build(&svg(&a)).unwrap();
    let id: String = (0..2000).map(|_| 'a').collect();
    let mut b = format!("<g style=\"fill: \\75 rl(#{id}) red\">");
    for _ in 0..200 {
        b.push_str("<rect width=\"5\" height=\"5\"/>");
    }
    b.push_str("</g>");
    build(&svg(&b)).unwrap();
    let mut c = format!(
        "<style>path{{stroke-dasharray:{long_dash};stroke:red}} .k{{d:path('M0 0 L5 5 {}')}}</style>",
        "L1 1 ".repeat(500)
    );
    for _ in 0..300 {
        c.push_str("<path class=\"k\"/>");
    }
    let t = build(&svg(&c)).unwrap();
    // 規則の宣言は 1 度だけ置き場に書く
    assert!(t.held_bytes() < 200_000, "{}", t.held_bytes());
    // 規則の並びの d・破線を多くの図形でない要素に当てる：鍵は当たる要素ごとに積んでから除く（単位 3 の 2 回目のレビュー）
    for (rule, el, n) in [
        ("*{stroke-dasharray:1;d:path('M0 0')}", "<a/>", 600),
        ("*{stroke-dasharray:1;d:path('M0 0')}", "<a/>", 50_000),
        ("*{stroke-dasharray: 1 2}", "<g/>", 20_000),
    ] {
        let doc = svg(&format!("<style>{rule}</style>{}", el.repeat(n)));
        build(&doc).unwrap();
        let d = crate::doc::parse(doc.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
        d.build(&crate::Resources::NONE, &Never).unwrap();
    }
    // 長い url の塗りが 1 つだけなら、ほかの図形の手間はその長さで数えない（単位 3 の 2 回目のレビュー）
    let long: String = "a".repeat(20_000);
    let doc = svg(&format!(
        "<rect fill=\"url(#{long}) red\" width=\"5\" height=\"5\"/>{}",
        "<rect fill=\"blue\" width=\"5\" height=\"5\"/>".repeat(20_000)
    ));
    build(&doc).unwrap();
    let d = crate::doc::parse(doc.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
    let e = d.estimate_build(&crate::Resources::NONE, &Never).unwrap();
    assert!(e.work < 200_000_000, "{}", e.work);
    // use の中身は use から受け継ぐ（祖先の並びの外の url も数える）
    let doc = svg(&format!(
        "<defs><rect id=\"r\" width=\"5\" height=\"5\"/></defs>{}",
        format!("<use href=\"#r\" fill=\"url(#{long}) red\"/>").repeat(50)
    ));
    build(&doc).unwrap();
}

/// 読む段の見積もりが使う宣言の鍵と読んだ結果の大きさが、木の型と同じ。
#[test]
fn decl_sizes_match_the_estimate() {
    assert_eq!(size_of::<super::DeclKey>() as u64, crate::doc::weights::KEY_BYTES);
    assert_eq!(size_of::<super::DeclSlot>() as u64, crate::doc::weights::SLOT_BYTES);
    // 群の表と開いた要素の積み上げ（C1）
    assert_eq!(size_of::<crate::tree::Group>() as u64, crate::doc::weights::GROUP_BYTES);
    assert_eq!(size_of::<crate::tree::Template>() as u64, crate::doc::weights::TEMPLATE_BYTES);
    assert_eq!(size_of::<crate::tree::Effect>() as u64, crate::doc::weights::EFFECT_BYTES);
    assert_eq!(size_of::<crate::tree::Op>() as u64, crate::doc::weights::OP_BYTES);
    assert_eq!(size_of::<crate::tree::MaskInfo>() as u64, crate::doc::weights::MASK_BYTES);
    assert_eq!(size_of::<crate::tree::FilterUse>() as u64, crate::doc::weights::FUSE_BYTES);
    assert_eq!(crate::tree::flat::task_size(), crate::doc::weights::TASK_BYTES);
    assert_eq!(crate::tree::flat::chain_step_size(), crate::doc::weights::CHAIN_STEP_BYTES);
    assert_eq!(crate::tree::flat::link_size(), crate::doc::weights::LINK_BYTES);
    assert_eq!(super::ctx_edge_size(), crate::doc::weights::CTX_EDGE_BYTES);
    assert_eq!(size_of::<super::Open>() as u64, crate::doc::weights::OPEN_BYTES);
    assert_eq!(size_of::<crate::tree::shape::ShapeRec>() as u64, crate::doc::weights::SHAPE_REC_BYTES);
    // 照明の中身の箱（M4 の単位 E2d）
    assert_eq!(
        super::lit::sizes(),
        [crate::doc::weights::LIT_BOX_BYTES, crate::doc::weights::LIT_DECL_BYTES, crate::doc::weights::LIT_RUN_BYTES]
    );
}

/// 群の多い文書（use で 400 回写した不透明度の群）も、木を作る段の見積もりの内で作る（群の表の上限。C1）。
#[test]
fn many_groups_fit_the_estimate() {
    let mut doc = String::from(
        "<defs><g id=\"g\" opacity=\".5\"><rect width=\"5\" height=\"5\" fill=\"red\" stroke=\"blue\"/><g style=\"mix-blend-mode:multiply\"><rect width=\"3\" height=\"3\"/></g></g></defs>",
    );
    for k in 0..400 {
        doc.push_str(&format!("<use href=\"#g\" x=\"{}\" style=\"isolation:isolate\"/>", k % 90));
    }
    let t = build(&svg(&doc)).unwrap();
    assert_eq!(t.groups.as_slice().len(), 1200);
}

/// `all: inherit` で親の opacity・mix-blend-mode・isolation を受け継ぐ要素も、群の表の上限に数える。
#[test]
fn all_inherit_groups_fit_the_estimate() {
    let mut doc = String::from("<g opacity=\".5\" style=\"mix-blend-mode:multiply\">");
    for k in 0..400 {
        doc.push_str(&format!(
            "<g style=\"all:inherit\"><rect x=\"{}\" width=\"5\" height=\"5\"/><rect width=\"3\" height=\"3\"/></g>",
            k % 90
        ));
    }
    doc.push_str("</g>");
    let t = build(&svg(&doc)).unwrap();
    assert_eq!(t.groups.as_slice().len(), 401);
}

/// 根の svg の `background` のまとめは、最後の層の色を `background-color` として描く（Chrome と同じ。外の url の画像は描かない。
/// まとめの後ろの `background-color` が勝ち、色のないまとめは透明に戻す。ADR-99 (4)）。形は Chrome と同じに確かめ（ADR-101）、
/// グラデーションと data: の画像の層は NotYet（後ろの宣言や長い名前の background-image でも消えない。ADR-102）。根を描かない
/// （viewBox の幅が 0・display: none など）ときも背景は塗る（Chrome と同じ。ADR-102）。
#[test]
fn background_shorthand() {
    use crate::pixmap::PixmapMut;
    use crate::plan::RenderOptions;
    let pixel = |attrs: &str| -> Result<[u8; 4], Error> {
        let t = build(&format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\" {attrs}><rect width=\"1\" height=\"1\"/></svg>"
        ))?;
        let plan = t.plan(&RenderOptions::DEFAULT, &Never).unwrap();
        let mut px = vec![0u8; 10 * 10 * 4];
        plan.render(&mut PixmapMut::new(&mut px, 10, 10, 40).unwrap(), &Never).unwrap();
        let i = (5 * 10 + 5) * 4;
        Ok([px[i], px[i + 1], px[i + 2], px[i + 3]])
    };
    let style = |v: &str| pixel(&format!("style=\"{v}\"")).unwrap();
    const LIME: [u8; 4] = [0, 255, 0, 255];
    const RED: [u8; 4] = [255, 0, 0, 255];
    const NONE: [u8; 4] = [0, 0, 0, 0];
    assert_eq!(style("background: lime"), LIME);
    assert_eq!(style("background: url(x.png) center / cover no-repeat #0000ff80"), [0, 0, 128, 128]);
    assert_eq!(style("background: none"), NONE);
    assert_eq!(style("background: calc(50%) lime"), LIME);
    // 色は最後の層だけ（前の層の色は壊れた形で、宣言ごと無視する）
    assert_eq!(style("background-color: lime; background: red, url(x.png)"), LIME);
    assert_eq!(style("background: url(a.png), lime"), LIME);
    // 後ろが勝つ
    assert_eq!(style("background: lime; background-color: transparent"), NONE);
    assert_eq!(style("background-color: lime; background: url(x.png)"), NONE);
    // 壊れた形は無視する（Chrome と同じ。どれも前の lime が残る）
    for bad in [
        "lime red",
        "center /",
        "banana",
        "left red top",
        "left right red",
        "1px 2px 3px red",
        "10deg red",
        "center red / cover",
        "center / -5px red",
        "repeat red no-repeat",
    ] {
        assert_eq!(style(&format!("background-color: lime; background: {bad}")), LIME, "{bad}");
    }
    // Chrome では壊れた形（単位 3 の 4 回目のレビュー）
    for bad in ["element(#a) red", "cross-fade(url(a) 50%, url(b)) red", "calc(10deg) red", "center / calc(5deg) red"] {
        assert_eq!(style(&format!("background-color: lime; background: {bad}")), LIME, "{bad}");
    }
    // 正しい形（箱の text・border-area と、長さの min・max・clamp も。単位 3 の 4 回目のレビュー）
    for good in [
        "left 10px top 5px red",
        "center / 10px auto red",
        "top left red",
        "repeat-x fixed padding-box red",
        "text red",
        "border-box text red",
        "padding-box border-area red",
        "min(1px, 2px) red",
        "clamp(1px, 2px, 3px) red",
        "center / min(5px, 2px) red",
        "url(x.png) red",
    ] {
        assert_eq!(style(&format!("background-color: lime; background: {good}")), RED, "{good}");
    }
    let not_yet = |attrs: &str| matches!(pixel(attrs), Err(Error::Unsupported(_)));
    // グラデーションと data: の画像の層はまだ描かない（包む関数の中も）
    for g in [
        "linear-gradient(red, red) lime",
        "-webkit-linear-gradient(top, red, red) lime",
        "url(a), radial-gradient(red, red)",
        "image-set(linear-gradient(red, red) 1x) lime",
        "-webkit-cross-fade(linear-gradient(red, red), url(b), 50%) lime",
        "url(\"data:image/svg+xml,%3Csvg/%3E\") lime",
        "url(data:image/gif;base64,R0lGOD) lime",
        // image() の色の画像と、前に空白のある data:（単位 3 の 5 回目のレビュー）
        "image(red) lime",
        "url(a), image-set(image(red) 1x) lime",
        "url(\" data:image/gif;base64,R0lGOD\") lime",
    ] {
        assert!(not_yet(&format!("style='background: {g}'")), "{g}");
    }
    assert!(not_yet("style=\"background-image: image(red)\""));
    // 印は後ろの background-color や長い名前の background-image で消えない（単位 3 の 4 回目のレビュー）
    assert!(not_yet("style=\"background: linear-gradient(red,red) lime; background-color: blue\""));
    assert!(not_yet("style=\"background-color: blue\"><style>svg { background: linear-gradient(red,red) }</style"));
    assert!(not_yet("style=\"background-image: linear-gradient(red,red)\""));
    assert!(not_yet("style=\"background-image: url(a.png), url('data:image/png;base64,AA')\""));
    // 画像の層を後ろで none にすれば描く
    assert_eq!(style("background: linear-gradient(red,red) lime; background-image: none"), LIME);
    assert_eq!(style("background-image: url(x.png); background-color: lime"), LIME);
    // 根を描かなくても背景は塗る（display: none と偽の条件の根は中身も描く。Chrome と同じ。ADR-102）
    assert_eq!(pixel("viewBox=\"0 0 0 0\" style=\"background: red\"").unwrap(), RED);
    assert_eq!(pixel("transform=\"scale(0)\" style=\"background: red\"").unwrap(), RED);
    assert_eq!(pixel("style=\"display: none; background: red\"").unwrap(), RED);
    assert_eq!(pixel("systemLanguage=\"xx\" style=\"background: red\"").unwrap(), RED);
    // 規則で書いても同じ（!important と後ろ勝ち）
    assert_eq!(
        pixel("class=\"k\"><style>.k { background: red !important } svg { background: lime }</style").unwrap(),
        RED
    );
}

/// 根の svg の background-color を描く（resvg・Chrome と同じ。ADR-97 (4)）。1 画素より細い線は 1 画素の線を太さの α で
/// 描く（Chrome・resvg の細い線。ADR-183）。
#[test]
fn background_and_hairlines() {
    let a = alpha_at(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"100\" height=\"100\" style=\"background-color: #0000ff80\"><rect x=\"20\" y=\"20\" width=\"10\" height=\"10\"/></svg>",
    );
    assert_eq!((a(5, 5), a(25, 25)), (128, 255));
    let a = alpha_at(&svg("<path d=\"M10 50.5 H90\" stroke=\"black\" stroke-width=\"0.3\"/>"));
    // 1 画素の幅で、α は太さ（255 × ⌊0.3 × 256⌋ ≫ 8 = 75。ADR-183）
    assert_eq!(a(50, 50), 75);
    assert_eq!(a(50, 49), 0);
}

/// 細い線は継ぎ目を作らない（Skia の細い線。角の外の画素は Chrome で 0）が、Chrome が枠の描き方で描く rect（角の丸みなし・
/// miter・miterlimit ≥ √2・破線なし・軸にそった変形）は角を四角くする（resvg の試験の枠の角の画素は Chrome で α 64。rotate(90)
/// の rect も同じ。ADR-103）。
#[test]
fn thin_rect_frames_keep_square_corners() {
    let corner = |body: &str| alpha_at(&svg(body))(0, 0);
    let s = "fill=\"none\" stroke=\"black\"";
    assert_eq!(corner(&format!("<rect x=\"1\" y=\"1\" width=\"10\" height=\"10\" {s}/>")), 64);
    assert_eq!(
        corner(&format!("<rect x=\"1\" y=\"1\" width=\"10\" height=\"10\" {s} transform=\"rotate(90 6 6)\"/>")),
        64
    );
    for other in [
        format!("<path d=\"M1 1 H11 V11 H1 Z\" {s}/>"),
        format!("<rect x=\"1\" y=\"1\" width=\"10\" height=\"10\" {s} stroke-linejoin=\"round\"/>"),
        format!("<rect x=\"1\" y=\"1\" width=\"10\" height=\"10\" {s} stroke-miterlimit=\"1.2\"/>"),
        format!("<rect x=\"1\" y=\"1\" width=\"10\" height=\"10\" rx=\"0.001\" {s}/>"),
    ] {
        assert_eq!(corner(&other), 0, "{other}");
    }
}

/// `background` のまとめを規則で多くの要素に当てても、読む段の手間は要素の数 × 値の長さにならない（宣言ごとに 1 度だけ色の
/// 範囲を求める。単位 3 の 3 回目のレビュー）。
#[test]
fn background_shorthand_is_checked_once_per_declaration() {
    let work = |layers: usize, elements: usize| {
        let value: String = (0..layers).map(|_| "url(a),").collect::<String>() + "red";
        let doc = svg(&format!("<style>*{{background: {value}}}</style>{}", "<g/>".repeat(elements)));
        crate::doc::estimate_parse(doc.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap().work
    };
    let (a, b) = (work(500, 500), work(1000, 1000));
    // 値と要素をどちらも 2 倍にしても、手間はおよそ 2 倍（2 乗なら 4 倍）
    assert!(b < a * 3, "{a} → {b}");
}

/// まだ描かないので NotYet にするもの（単位 3 の 4 回目のレビュー：どれも黙って違う絵になっていた）：CSS の個別の変形と
/// offset-path・display: contents・mask のまとめの形・clip-path の shape()。none と url ただ 1 つの mask は今のまま。
#[test]
fn more_not_yet_features() {
    let r = "<rect width=\"5\" height=\"5\"";
    assert_eq!(not_yet(&format!("{r} style=\"offset-path: path('M0 0 L12 12')\"/>")), Later::CssTransform);
    // 個別の変形は描く（ADR-113 (1)）
    for css in ["translate: 10px 10px", "rotate: 90deg", "scale: 3", "rotate: x 30deg", "translate: 1px 2px 3px"] {
        assert_eq!(build(&svg(&format!("{r} style=\"{css}\"/>"))).unwrap().nodes.len(), 1, "{css}");
    }
    // display: contents：g は子を描き、rect は描かない（ADR-114 (8)）
    assert_eq!(
        build(&svg("<g style=\"display: contents\"><rect width=\"5\" height=\"5\"/></g>")).unwrap().nodes.len(),
        1
    );
    assert_eq!(build(&svg(&format!("{r} style=\"display: contents\"/>"))).unwrap().nodes.len(), 0);
    // 箱を作らない g の clip-path・mask・opacity は使わない
    assert_eq!(
        build(&svg("<clipPath id=\"c\"><rect/></clipPath><g style=\"display: contents\" opacity=\".5\" clip-path=\"url(#c)\"><rect width=\"5\" height=\"5\"/></g>"))
            .unwrap()
            .nodes
            .len(),
        1
    );
    let m = "<mask id=\"m\"><rect width=\"5\" height=\"5\"/></mask>";
    // グラデーションの画像と層 2 つ以上の mask はまだ描かない（M7。ADR-136）
    for css in [
        "mask: linear-gradient(transparent, transparent)",
        "mask: url(#m), url(#m)",
        "mask-image: url(#m), none",
        "-webkit-mask-image: radial-gradient(red, blue)",
    ] {
        assert_eq!(not_yet(&format!("{m}{r} style=\"{css}\"/>")), Later::Mask, "{css}");
    }
    // url だけの mask は描く（M3 の C2。ADR-123）。まとめの言葉のある層 1 つの url も（C2b-B。ADR-136）
    for css in ["mask: url(#m)", "mask: url(#m) luminance", "mask: url(#m) no-repeat", "-webkit-mask: url(#m) padding"]
    {
        assert!(build(&svg(&format!("{m}{r} style=\"{css}\"/>"))).is_ok(), "{css}");
    }
    for p in ["clip-path", "-webkit-clip-path"] {
        let css = format!("{p}: shape(from 0 0, line to 20px 0, line to 0 20px, close)");
        assert_eq!(not_yet(&format!("{r} style=\"{css}\"/>")), Later::Clip, "{css}");
    }
    // none は描く
    for css in ["translate: none", "rotate: none", "scale: none", "offset-path: none", "mask: none", "display: inline"]
    {
        assert!(build(&svg(&format!("{r} style=\"{css}\"/>"))).is_ok(), "{css}");
    }
}

/// 単位 3 の 5 回目のレビュー：overflow-x・overflow-y も入れ子の svg を切るかを決め（どちらかが見えない値なら切る側）、
/// content-visibility: hidden は入れ物・use・根の中身を描かず、`all` は direction・unicode-bidi のほかを同じ言葉にし、
/// `offset` のまとめは CSS の変形（NotYet）、根の display: contents は block（描く）。
#[test]
fn unit3_round5_properties() {
    let nested =
        |style: &str| format!("<svg width=\"5\" height=\"5\" style=\"{style}\"><rect width=\"9\" height=\"9\"/></svg>");
    // 切るかは計算した overflow-x だけで決まる（overflow-y は見ない。書いていなければ UA の hidden。Chrome と同じ。C6 の 1 回目の
    // レビュー）
    for style in ["overflow-y: scroll", "overflow-y: visible", "overflow: hidden visible", "overflow: clip"] {
        let p = pixel_at(&svg(&nested(style)));
        assert_eq!((p(2, 2)[3], p(7, 7)[3]), (255, 0), "{style}");
    }
    for style in [
        "overflow: visible",
        "overflow-x: visible; overflow-y: auto",
        "overflow: visible; overflow-x: visible",
        "overflow-x: visible",
        "overflow: visible hidden",
        "overflow: auto hidden",
        "overflow: visible; overflow-y: hidden",
    ] {
        let p = pixel_at(&svg(&nested(style)));
        assert_eq!((p(2, 2)[3], p(7, 7)[3]), (255, 255), "{style}");
    }
    // まとめと overflow-x の両方を書いて切るかが食い違う（勝ち負けが残らない）と inherit はまだ描かない
    for style in ["overflow: visible; overflow-x: hidden", "overflow: hidden; overflow-x: visible", "overflow: inherit"]
    {
        assert_eq!(not_yet(&nested(style)), Later::Viewport, "{style}");
    }
    let count = |src: &str| build(src).unwrap().nodes.len();
    let r = "<rect width=\"5\" height=\"5\"/>";
    assert_eq!(count(&svg(&format!("<g style=\"content-visibility: hidden\">{r}</g>{r}"))), 1);
    assert_eq!(count(&svg(&format!("<g style=\"content-visibility: auto\">{r}</g>{r}"))), 2);
    assert_eq!(
        count(&svg(&format!(
            "<defs><g id=\"a\">{r}</g></defs><use href=\"#a\" style=\"content-visibility: hidden\"/>"
        ))),
        0
    );
    assert_eq!(
        count(&format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"9\" height=\"9\" style=\"content-visibility: hidden\">{r}</svg>"
        )),
        0
    );
    // all: initial は塗りを初期の黒に、all: inherit は親の塗りに（書いた属性より強い）
    let fill = |body: &str| build(&svg(body)).unwrap().nodes.as_slice().first().map(|n| n.fill);
    assert_eq!(fill(&format!("<g fill=\"red\" style=\"all: initial\">{r}</g>")), Some([0.0, 0.0, 0.0, 1.0]));
    assert_eq!(
        fill("<g fill=\"lime\"><g fill=\"red\" style=\"all: inherit\"><rect width=\"5\" height=\"5\"/></g></g>"),
        Some([0.0, 255.0, 0.0, 1.0])
    );
    // 前に書いた変形の個別のプロパティも all で初期に戻る
    assert!(build(&svg(&format!("<style>g {{ translate: 5px }}</style><g style=\"all: unset\">{r}</g>"))).is_ok());
    assert_eq!(not_yet(&format!("<g style=\"offset: path('M0 0 L9 9')\">{r}</g>")), Later::CssTransform);
    assert_eq!(
        count(&format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"9\" height=\"9\" style=\"display: contents\">{r}</svg>"
        )),
        1
    );
}

/// CSS の洗い出し（ADR-103）：根の箱のプロパティ（border・padding・margin・角の丸み・box-shadow・position・
/// scrollbar-gutter・根の mask）、どの要素の outline、rect の論理の大きさは、初期の値と同じ絵にならなければ NotYet。
/// `-webkit-opacity`・`-webkit-transform` は Chrome の別名として読む。
#[test]
fn css_box_properties() {
    let root = |style: &str| {
        build(&format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"20\" height=\"20\" style=\"{style}\"><rect width=\"5\" height=\"5\"/></svg>"
        ))
    };
    let refused = |r: Result<Tree, Error>| match r {
        Err(Error::Unsupported(u)) => match u.feature {
            Feature::NotYet(l) => Some(l),
            _ => None,
        },
        _ => None,
    };
    for style in [
        "padding: 10px",
        "margin: 5px",
        "margin-inline-start: 1px",
        "border: 1px solid red",
        "border-left-style: dashed",
        "-webkit-border-before: 2px dotted",
        "border-radius: 4px",
        "-webkit-border-bottom-right-radius: 3px",
        "box-shadow: 0 0 2px red",
        "position: relative",
        "scrollbar-gutter: stable",
        "outline: auto",
        "border-image: linear-gradient(red, red) 1",
    ] {
        assert!(box_warned(&root(style)), "{style}");
    }
    assert_eq!(refused(root("mask: url(#missing)")), Some(Later::Mask));
    for style in [
        "padding: 0",
        "margin: 0 auto",
        "border: none",
        "border: 0",
        "border-width: 5px; border-color: red",
        "border-radius: 0 0px 0%",
        "box-shadow: none",
        "position: static",
        "outline: none",
        "mask: none",
        "padding: initial",
        "margin: inherit",
    ] {
        assert!(box_plain(&root(style)), "{style}");
    }
    // 規則で書いても同じ
    assert!(box_warned(&build(&svg("<style>svg { margin: 4px }</style><rect width=\"5\" height=\"5\"/>"))));
    // 根でない要素の箱のプロパティは効かない（Chrome と同じ）。outline はどの要素も、論理の大きさは rect だけ
    let r = "<rect width=\"5\" height=\"5\"";
    assert!(box_plain(&build(&svg(&format!("<g style=\"padding: 10px; border: 2px solid; margin: 3px\">{r}/></g>")))));
    assert!(box_warned(&build(&svg(&format!("{r} style=\"outline: 1px solid red\"/>")))));
    assert!(box_warned(&build(&svg(&format!("<g style=\"outline-style: auto\">{r}/></g>")))));
    // rect の論理の大きさは width・height と同じ組（ADR-113 (1)）
    assert_eq!(build(&svg(&format!("{r} style=\"inline-size: auto\"/>"))).unwrap().nodes.len(), 0);
    let t = build(&svg(&format!("{r} style=\"-webkit-logical-height: 3px\"/>"))).unwrap();
    assert_eq!(t.nodes.as_slice()[0].bounds.y1, 3.0);
    assert!(build(&svg(&format!("<g style=\"inline-size: 5px; outline: none\">{r}/></g>"))).is_ok());
    // outline: inherit は親の印
    assert!(box_warned(&build(&svg(&format!(
        "<g style=\"outline: 1px solid\"><g style=\"outline: inherit\">{r}/></g></g>"
    )))));
    // Chrome の別名
    // 塗りだけの rect の不透明度は α に掛ける（C1）
    let t = build(&svg(&format!("{r} style=\"-webkit-opacity: 0.5\"/>"))).unwrap();
    assert_eq!(t.nodes.as_slice()[0].fill[3], 0.5);
    let t = build(&svg(&format!("{r} style=\"-webkit-transform: translate(10px, 0)\"/>"))).unwrap();
    assert_eq!(t.nodes.as_slice()[0].transform.e, 10.0);
    // CSS の width・height の大きさの言葉は auto と同じ（rect を描かない。Chrome と同じ）。属性では壊れた値
    for w in ["stretch", "min-content", "fit-content", "-webkit-fill-available"] {
        assert_eq!(build(&svg(&format!("{r} style=\"width: {w}\"/>"))).unwrap().nodes.len(), 0, "{w}");
    }
    assert_eq!(build(&svg("<rect width=\"stretch\" height=\"5\" style=\"width: 5px\"/>")).unwrap().nodes.len(), 1);
}

/// switch は SVG の名前空間の子から最初の 1 つを選ぶ：条件の属性を持つ要素は条件が通れば、持たない要素（title・知らない
/// 要素など）はそのまま選んで何も描かない。ほかの名前空間の要素と foreignObject（ADR-78 (6)）は飛ばす（Chrome と同じ。
/// resvg の structure/switch/non-SVG-child。ADR-103）。
#[test]
fn switch_selects_like_chrome() {
    let r = "<rect width=\"5\" height=\"5\"/>";
    let count = |first: &str| build(&svg(&format!("<switch>{first}{r}</switch>"))).unwrap().nodes.len();
    for first in [
        "<random/>",
        "<title>t</title>",
        "<desc/>",
        "<linearGradient id=\"g\"/>",
        "<random systemLanguage=\"xx\"/>",
        // clipPath と discard は条件を照らさずに選ぶ。XHTML の名前空間の拡張は真（単位 3 の 6 回目のレビュー。ADR-104）
        "<clipPath id=\"c\" systemLanguage=\"xx\"/>",
        "<discard systemLanguage=\"xx\"/>",
        "<g requiredExtensions=\"http://www.w3.org/1999/xhtml\"/>",
        "<g requiredExtensions=\"http://www.w3.org/1998/Math/MathML http://www.w3.org/1999/xhtml\"/>",
    ] {
        assert_eq!(count(first), 0, "{first}");
    }
    for first in [
        "<foo:bar xmlns:foo=\"http://x\"/>",
        "<rect width=\"5\" height=\"5\" systemLanguage=\"xx\"/>",
        "<g requiredExtensions=\"http://x\"/>",
        "<g requiredExtensions=\"\"/>",
        "<g requiredExtensions=\"http://www.w3.org/1999/xhtml http://x\"/>",
        "<symbol id=\"s\" systemLanguage=\"xx\"/>",
        "<foreignObject width=\"5\" height=\"5\"/>",
        "text ",
    ] {
        assert_eq!(count(first), 1, "{first}");
    }
}

/// 単位 3 の 6 回目のレビュー：CSS の箱のプロパティは Chrome と同じ形だけを受け（壊れた値は前の宣言を生かす）、根の中身を
/// 描かなくても確かめ、rect の論理の大きさは全体の言葉でも勝つ（all の分けたものは除く）。offset は道があるときだけ、
/// overflow: overlay は auto、CSS の width の大きさの関数は auto、背景の image-set の文字列と tab を含む URL も data:。
#[test]
fn unit3_round6() {
    let root = |attrs: &str| {
        build(&format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"20\" height=\"20\" {attrs}><rect width=\"5\" height=\"5\"/></svg>"
        ))
    };
    let notyet = |r: Result<Tree, Error>| match r {
        Err(Error::Unsupported(u)) => match u.feature {
            Feature::NotYet(l) => Some(l),
            _ => None,
        },
        _ => None,
    };
    for style in [
        "border: 5px solid red; border: 5px soild red",
        "border-radius: 4px / 2px",
        "scrollbar-gutter: stable both-edges",
        "border-image-source: linear-gradient(red, red)",
        "outline: thick dashed",
    ] {
        assert!(box_warned(&root(&format!("style=\"{style}\""))), "{style}");
    }
    // -webkit-mask-box-image は mask の一種として断る（Chrome は根を切る。単位 B の 2 回目のレビュー）
    for style in [
        "-webkit-mask-box-image-source: linear-gradient(black, transparent)",
        "-webkit-mask-box-image: linear-gradient(black, transparent)",
    ] {
        assert_eq!(notyet(root(&format!("style=\"{style}\""))), Some(Later::Mask), "{style}");
    }
    assert!(box_plain(&root("style=\"-webkit-mask-box-image: none\"")));
    for style in [
        "padding: banana",
        "border-radius: 0 / 0",
        "outline: 2px red",
        "position: banana",
        "margin: 0 auto 0",
        "border: 5px red",
    ] {
        assert!(root(&format!("style=\"{style}\"")).is_ok(), "{style}");
    }
    // 根の中身を描かない文書（viewBox の幅が 0）でも根の箱を確かめる
    assert!(box_warned(&root("viewBox=\"0 0 0 10\" style=\"border: 5px solid red\"")));
    assert!(box_warned(&root("viewBox=\"0 0 0 10\" style=\"outline: 5px solid red\"")));
    let _ = notyet;
    // 論理の大きさは全体の言葉でも幅の属性に勝つ（width と同じ組。初期の値は auto で描かない）。all の分けたものは勝たない
    let r = "<rect width=\"5\" height=\"5\"";
    for w in ["initial", "unset", "revert"] {
        assert_eq!(build(&svg(&format!("{r} style=\"inline-size: {w}\"/>"))).unwrap().nodes.len(), 0, "{w}");
    }
    assert!(build(&svg(&format!("{r} style=\"inline-size: inherit\"/>"))).is_ok());
    assert_eq!(build(&svg(&format!("{r} style=\"all: initial; width: 5px; height: 5px\"/>"))).unwrap().nodes.len(), 1);
    // offset は道があるときだけ
    for css in ["offset: auto", "offset: normal", "offset: 30px 30px none", "offset: none"] {
        assert!(build(&svg(&format!("{r} style=\"{css}\"/>"))).is_ok(), "{css}");
    }
    for css in ["offset: path('M0 0 L5 5')", "offset: ray(45deg)"] {
        assert_eq!(not_yet(&format!("{r} style=\"{css}\"/>")), Later::CssTransform, "{css}");
    }
    // overflow: overlay は auto（入れ子の svg を切らない）
    let nested = "<svg width=\"5\" height=\"5\" style=\"overflow: overlay\"><rect width=\"9\" height=\"9\"/></svg>";
    assert_eq!(build(&svg(nested)).unwrap().nodes.len(), 1);
    // width の大きさの関数は auto
    for f in [
        "calc-size(auto, size)",
        "calc-size(fit-content, 10px)",
        "calc-size(calc-size(auto, size), size)",
        "anchor-size(width)",
    ] {
        assert_eq!(build(&svg(&format!("{r} style=\"width: {f}\"/>"))).unwrap().nodes.len(), 0, "{f}");
    }
    // 背景の image-set の文字列の data: と、tab を含む URL の data:
    for bg in ["image-set(\"data:image/png;base64,AA\" 1x) lime", "url(\"da\tta:image/png;base64,AA\") lime"] {
        let doc = svg(&format!("<style>svg {{ background: {bg} }}</style>"));
        assert_eq!(notyet(build(&doc)), Some(Later::BackgroundImage), "{bg}");
    }
    assert!(build(&svg("<style>svg { background: image-set(\"a.png\" 1x) lime }</style>")).is_ok());
}

/// 単位 3 の 7 回目のレビュー：width の大きさの関数は Chrome が auto にする形だけ（fit-content() と、fallback のある anchor-size() と、
/// 壊れた引数は壊れた値として捨てる。長さになる calc-size() は M7 から計算する）。箱のプロパティの負の太さは壊れた値、読めない部品
/// （色の関数・知らない単位・関数・知らない言葉）は NotYet。offset の箱の言葉だけは道でない。
#[test]
fn unit3_round7() {
    let r = "<rect width=\"5\" height=\"5\"";
    for f in [
        "fit-content(10px)",
        "-webkit-fit-content(10px)",
        "calc-size(10px)",
        "calc-size(banana)",
        "calc-size(any, 10px)",
        "calc-size(30px, size)",
        "anchor-size(banana)",
        "anchor-size(width, 10px)",
        "anchor-size(--a width, 30px)",
    ] {
        assert_eq!(build(&svg(&format!("{r} style=\"width: {f}\"/>"))).unwrap().nodes.len(), 1, "{f}");
    }
    assert_eq!(build(&svg(&format!("{r} style=\"width: anchor-size(--a self-inline)\"/>"))).unwrap().nodes.len(), 0);
    let root = |style: &str| {
        build(&format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"20\" height=\"20\" style=\"{style}\"><rect width=\"5\" height=\"5\"/></svg>"
        ))
    };
    let css_box = |r: Result<Tree, Error>| box_warned(&r);
    for style in [
        "border: 5px solid red; border: -5px red",
        "border: 5px solid oklch(0 0 0)",
        "border: 5px solid color-mix(in srgb, red, blue)",
        "border: 1dvw solid red",
        "border: banana",
        "padding: 5dvh",
        "padding: calc(5px)",
        "margin: var(--m, 5px)",
        "border-radius: calc(4px)",
    ] {
        assert!(css_box(root(style)), "{style}");
    }
    for style in [
        "border: -5px red",
        "border: none -5px red",
        "margin: var(--m)",
        "margin: banana",
        "padding: -1px",
        "border: 5 solid",
    ] {
        assert!(root(style).is_ok(), "{style}");
    }
    // sumie の読まない色の関数の宣言の @supports は分からない（効けば断る。単位 3 の 8 回目のレビュー）
    assert!(matches!(
        build(&svg("<style>@supports (border: 1px solid oklch(0 0 0)) { svg { border: 5px solid red } }</style>")),
        Err(Error::Unsupported(u)) if u.feature == Feature::NotYet(Later::Supports)
    ));
    assert!(box_warned(&build(&svg(&format!("{r} style=\"outline: 5px solid red; outline: -1px red\"/>")))));
    for css in ["offset: border-box", "offset: view-box 50%", "offset: fill-box 30%"] {
        assert!(build(&svg(&format!("{r} style=\"{css}\"/>"))).is_ok(), "{css}");
    }
    // 幅 0 の viewBox の文書の子の outline は描かない（断らない）
    let zv = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 0 10\"><rect width=\"5\" height=\"5\" style=\"outline: 2px solid red\"/></svg>";
    assert!(build(zv).is_ok());
}

/// 単位 3 の 8 回目のレビュー：calc-size の第 2 引数の頭・`@supports` の 3 値・枠の太さの割合・offset の形・箱の部品の重なり。
#[test]
fn unit3_round8() {
    let r = "<rect width=\"5\" height=\"5\"";
    let nodes = |css: &str| build(&svg(&format!("{r} style=\"{css}\"/>"))).unwrap().nodes.len();
    // calc-size：頭が読めなければ壊れた値（属性の幅で描く）。頭が読めれば続く字句は見ない（auto で描かない）
    for f in [
        "calc-size(auto, banana)",
        "calc-size(auto, 10)",
        "calc-size(auto, 10deg)",
        "calc-size(auto, red)",
        "calc-size(auto, {size})",
        "calc-size(auto, [size])",
        "calc-size(auto, banana size)",
        "calc-size(auto, size + )",
        "calc-size(auto,)",
        "calc-size(calc-size(auto, banana), size)",
    ] {
        assert_eq!(nodes(&format!("width: {f}")), 1, "{f}");
    }
    for f in [
        "calc-size(auto, size)",
        "calc-size(auto, size + 1px)",
        "calc-size(auto, calc(size))",
        "calc-size(auto, (size))",
        "calc-size(auto, size banana)",
        "calc-size(auto, 10px banana)",
        "calc-size(auto, size, size)",
        "calc-size(auto, 10px 10px)",
        "calc-size(auto, 50%)",
        "calc-size(-webkit-fill-available, size)",
        "calc-size(-webkit-min-content, size)",
        "calc-size(calc-size(auto, size), size)",
    ] {
        assert_eq!(nodes(&format!("width: {f}")), 0, "{f}");
    }
    // @supports：sumie が形を確かめずに受ける値は分からない。分からない条件の宣言が効けば断る
    let rect = "<rect width=\"40\" height=\"40\" fill=\"green\"/>";
    for cond in [
        "(border: banana)",
        "(padding: 5foo)",
        "(margin: constant(safe-area-inset-top))",
        "(border-radius: 5px foo())",
        "not (padding: 5foo)",
        "(fill: red) and (offset-path: ray(45deg))",
        "(width: calc-size(auto, banana)) or (offset-path: ray(45deg))",
        // 引数を確かめない画像の関数（C2b-B の 2 回目のレビュー。ADR-138）
        "(mask-image: image-set(foo))",
        "not (-webkit-mask-image: -webkit-cross-fade(foo))",
        "(background-image: image-set(foo))",
        "(mask: light-dark(url(#a), none))",
    ] {
        assert_eq!(
            not_yet(&format!("<style>@supports {cond} {{ rect {{ fill: red }} }}</style>{rect}")),
            Later::Supports,
            "{cond}"
        );
    }
    // 確かめた値の条件（真・偽）と、分からない条件でも効かない宣言は断らない
    let fill = |src: &str| {
        let t = build(&svg(src)).unwrap();
        t.nodes.as_slice().first().map(|n| n.fill)
    };
    let green = fill(rect);
    for cond in [
        "(border: solid dashed)",
        "(outline: 5px thick)",
        "(border: 5% solid)",
        "(offset: banana)",
        "(fill: red) and (offset-path: ray(45deg)) and (fill: banana)",
        // 個別の変形は確かめる（ADR-113 (1)）
        "(rotate: banana)",
        // calc-size() の式は M7 から確かめる
        "(width: calc-size(auto, banana))",
        "not (width: calc-size(auto, size + 1px))",
    ] {
        assert_eq!(fill(&format!("<style>@supports {cond} {{ rect {{ fill: red }} }}</style>{rect}")), green, "{cond}");
    }
    assert_ne!(
        fill(&format!("<style>@supports (border: 5px solid red) {{ rect {{ fill: red }} }}</style>{rect}")),
        green
    );
    assert_ne!(fill(&format!("<style>@supports (offset: 10px 20px) {{ rect {{ fill: red }} }}</style>{rect}")), green);
    // 当たらない規則・負ける宣言・偽の外の条件
    assert!(
        build(&svg(&format!("<style>@supports (offset-path: ray(45deg)) {{ circle {{ fill: red }} }}</style>{rect}")))
            .is_ok()
    );
    assert!(
        build(&svg("<style>@supports (offset-path: ray(45deg)) { rect { fill: red } }</style><rect width=\"4\" height=\"4\" style=\"fill: green\"/>"))
            .is_ok()
    );
    assert!(
        build(&svg(&format!(
            "<style>@media print {{ @supports (offset-path: ray(45deg)) {{ rect {{ fill: red }} }} }}</style>{rect}"
        )))
        .is_ok()
    );
    assert_eq!(
        not_yet(&format!(
            "<style>@supports (offset-path: ray(45deg)) {{ @media screen {{ rect {{ fill: red }} }} }}</style>{rect}"
        )),
        Later::Supports
    );
    // 分からない条件の中で層の名前を書いた文書は断る（層の順が条件で変わりうる）
    assert_eq!(
        not_yet(&format!("<style>@supports (offset-path: ray(45deg)) {{ @layer a {{ }} }}</style>{rect}")),
        Later::Supports
    );
    // 枠の太さの割合と、2 つ目の太さ・形・色は壊れた値（前の宣言が生きる）
    let root = |style: &str| {
        build(&format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"20\" height=\"20\" style=\"{style}\"><rect width=\"5\" height=\"5\"/></svg>"
        ))
    };
    let refused = |r: Result<Tree, Error>| match r {
        Err(Error::Unsupported(u)) => match u.feature {
            Feature::NotYet(l) => Some(l),
            _ => None,
        },
        _ => None,
    };
    let _ = refused;
    assert!(box_warned(&root("border: 5px solid red; border: 5% none")));
    assert!(box_warned(&build(&svg(&format!("{r} style=\"outline: 4px solid red; outline: 10% none\"/>")))));
    for style in [
        "border: none; border: 5px thick",
        "border: none; border: solid dashed",
        "border: none; border: red blue",
        "border: none; border: thin thick",
        "border: none; border: 5%",
    ] {
        assert!(root(style).is_ok(), "{style}");
    }
    assert_eq!(nodes("inline-size: -5px calc(1px)"), 1);
    // offset：道のない壊れた値は捨てる（前の道の宣言が生きる）。道のない正しい形は動かさない
    for bad in [
        "30px 30px 45deg",
        "banana",
        "45deg",
        "left left",
        "top 10px",
        "10px left",
        "1px 2px 3px 4px",
        "path('M0 0') banana banana",
    ] {
        assert_eq!(
            not_yet(&format!("<style>rect {{ offset: path('M0 0 L50 50') }}</style>{r} style=\"offset: {bad}\"/>")),
            Later::CssTransform,
            "{bad}"
        );
    }
    for ok in [
        "10px 20px",
        "left top",
        "top left",
        "center",
        "auto",
        "normal",
        "none",
        "auto / center",
        "10px 20px / left 5px top 5px",
        "left 5px bottom 10%",
        "border-box",
        "view-box 50%",
    ] {
        assert_eq!(nodes(&format!("offset: path('M0 0 L50 50'); offset: {ok}")), 1, "{ok}");
    }
    for moving in [
        "path('M0 0 L5 5') 30%",
        "ray(45deg) auto",
        "url(#p) 10px 30deg",
        "none 45deg",
        "border-box 45deg",
        "left 5px top",
    ] {
        assert_eq!(not_yet(&format!("{r} style=\"offset: {moving}\"/>")), Later::CssTransform, "{moving}");
    }
}

/// 単位 3 の 9 回目のレビュー：offset の anchor・CSS の `d` の文字列・`@supports` の分からない値・`@import` の supports・
/// `inverted-colors`。
#[test]
fn unit3_round9() {
    let r = "<rect width=\"5\" height=\"5\"";
    let rect = "<rect width=\"40\" height=\"40\" fill=\"green\"/>";
    // offset：anchor は auto か位置（normal は書けない）。前に位置も道もない `/` は壊れた値
    for bad in ["10px 10px / normal", "/ left", "none / normal", "/ auto", "auto / normal"] {
        assert_eq!(
            not_yet(&format!("<style>rect {{ offset: path('M0 0 L50 50') }}</style>{r} style=\"offset: {bad}\"/>")),
            Later::CssTransform,
            "{bad}"
        );
    }
    let fill = |src: &str| {
        let t = build(&svg(src)).unwrap();
        t.nodes.as_slice().first().map(|n| n.fill)
    };
    let green = fill(rect);
    let red_if = |cond: &str| {
        let src = format!("<style>@supports {cond} {{ rect {{ fill: red }} }}</style>{rect}");
        let t = build(&svg(&src)).unwrap_or_else(|e| panic!("{cond}: {e:?}"));
        t.nodes.as_slice().first().map(|n| n.fill)
    };
    for cond in ["(offset: / left)", "(offset: auto / normal)", "(offset: / auto)", "(offset: 10px 10px / normal)"] {
        assert_eq!(red_if(cond), green, "{cond}");
    }
    assert_ne!(red_if("(offset: 10px 10px / auto)"), green);
    // CSS の d：文字列が最後まで読めなければ壊れた値（前の宣言か d の属性が生きる）
    let bounds = |src: &str| build(&svg(src)).unwrap().nodes.as_slice().first().map(|n| n.bounds);
    let full = bounds("<path d=\"M0 0 H100 V100 H0 Z\"/>");
    for css in [
        "d: path('M0 0 H100 V100 H0 Z'); d: path('garbage')",
        "d: path('M0 0 H100 V100 H0 Z'); d: path('M0 0 H50 V50 H0 Z L')",
        "d: path('M0 0 H100 V100 H0 Z'); d: path('M0 0 H50 V50 H0 Z 1')",
    ] {
        assert_eq!(bounds(&format!("<path style=\"{css}\"/>")), full, "{css}");
    }
    assert_eq!(bounds("<path d=\"M0 0 H100 V100 H0 Z\" style=\"d: path('M0 0 H50 V50 H0 Z L')\"/>"), full);
    assert_eq!(bounds("<style>path { d: path(\"M0 0 H\\31 00 V100 H0 Z\") }</style><path d=\"M0 0 H5 V5 Z\"/>"), full);
    assert_eq!(red_if("(d: path('garbage'))"), green);
    assert_ne!(red_if("(d: path('M0 0 H5'))"), green);
    // `var()` のある宣言は、書き方が正しければ真（M7。Chrome と同じ）
    assert_ne!(red_if("(fill: var(--x))"), green);
    assert_ne!(red_if("(fill: var(--x, oklch(0.5 0.1 120)))"), green);
    assert_eq!(red_if("(fill: var(x))"), green);
    assert_ne!(red_if("(stroke-width: calc(1px + 2px))"), green);
    assert_ne!(red_if("(filter: blur(calc(1px + 2px)))"), green);
    assert_eq!(red_if("(banana: var(--x))"), green);
    // @supports：引数を確かめずに受ける関数と、sumie が読まないので壊れた値にした形と、知らないプロパティは分からない（filter の
    // 関数は M4 の単位 B から引数を確かめるので、壊れた引数は偽：下の並び）
    for cond in [
        "(clip-path: circle(banana))",
        "(clip-path: inset())",
        "(background-image: linear-gradient(banana))",
        "(fill: oklch(0.5 0.1 120))",
        "(fill: color-mix(in srgb, red, blue))",
        "(fill: rgb(from red r g b))",
        "(stroke-width: 1dvw)",
        "selector(:has(a))",
        "not selector(:has(a))",
        "font-tech(color-COLRv1)",
        "font-format(woff2)",
    ] {
        assert_eq!(
            not_yet(&format!("<style>@supports {cond} {{ rect {{ fill: red }} }}</style>{rect}")),
            Later::Supports,
            "{cond}"
        );
    }
    // 知らないプロパティの名前は偽（Chrome の知る `aspect-ratio` でも。既知の差）
    for cond in [
        "(fill: banana)",
        "(stroke-width: 5deg)",
        "(clip-path: banana)",
        "(filter: url(#f) banana)",
        "(filter: blur(banana))",
        "(filter: drop-shadow(banana))",
        "(filter: blur(-1px))",
        "(d: none none)",
        "(aspect-ratio: 1)",
        "(foo: bar)",
    ] {
        assert_eq!(red_if(cond), green, "{cond}");
    }
    assert_ne!(red_if("(filter: url(#f))"), green);
    // @import の supports(…)：宣言の形の誤りと閉じないかっこで文書ごと断らない
    for c in ["fill: banana", "foo: bar", "(fill: red", "fill: red"] {
        let src = format!("<style>@import url(a.css) layer(x) supports({c}); rect {{ fill: green }}</style>{rect}");
        assert!(build(&svg(&src)).is_ok(), "{c}");
    }
    assert_eq!(
        not_yet(&format!(
            "<style>@import url(a.css) layer(x) supports(offset-path: ray(45deg)); rect {{ fill: green }}</style>{rect}"
        )),
        Later::Supports
    );
    // inverted-colors は Chrome が持たない特徴（偽）
    assert_eq!(fill(&format!("<style>@media (inverted-colors: none) {{ rect {{ fill: red }} }}</style>{rect}")), green);
}

/// 単位 3 の 10 回目のレビュー：@media の入れ子のかっこの中の `,`・箱の言葉と anchor の offset・読まない色の言葉と有限でない
/// 数の @supports・寛容な並びで捨てた selector()・vector-effect と display の言葉。
#[test]
fn unit3_round10() {
    let rect = "<rect width=\"40\" height=\"40\" fill=\"green\"/>";
    let fill = |src: &str| {
        let t = build(&svg(src)).unwrap_or_else(|e| panic!("{src}: {e:?}"));
        t.nodes.as_slice().first().map(|n| n.fill)
    };
    let green = fill(rect);
    for q in [
        "@media ((min-width: 1px), print)",
        "@media not ((max-width: 1px), print)",
        "@media screen and ((min-width: 1px), print)",
        "@media (((min-width: 1px)), (max-width: 1px))",
        "@media ((min-width: 1px) and (min-height: 1px), print)",
    ] {
        assert_eq!(fill(&format!("<style>{q} {{ rect {{ fill: red }} }}</style>{rect}")), green, "{q}");
    }
    assert_eq!(fill(&format!("<style media=\"((min-width: 1px), print)\">rect {{ fill: red }}</style>{rect}")), green);
    assert_ne!(fill(&format!("<style>@media (min-width: 1px), print {{ rect {{ fill: red }} }}</style>{rect}")), green);
    // offset：箱の言葉に auto でない anchor を添えると Chrome は動かす
    let r = "<rect x=\"100\" y=\"100\" width=\"10\" height=\"10\"";
    for css in ["view-box / 50% 50%", "fill-box / center", "border-box / right bottom", "fill-box / 1px 0"] {
        assert_eq!(not_yet(&format!("{r} style=\"offset: {css}\"/>")), Later::CssTransform, "{css}");
    }
    for css in ["fill-box", "fill-box 10px", "fill-box / auto", "none / center", "10px 10px fill-box"] {
        assert!(build(&svg(&format!("{r} style=\"offset: {css}\"/>"))).is_ok(), "{css}");
    }
    // @supports：システムの色・-webkit- の言葉・有限でない数は分からない
    for cond in [
        "(fill: Canvas)",
        "(color: CanvasText)",
        "(fill: ActiveBorder)",
        "(fill: url(#a) Canvas)",
        "(fill-opacity: 1e400)",
    ] {
        assert_eq!(
            not_yet(&format!("<style>@supports {cond} {{ rect {{ fill: red }} }}</style>{rect}")),
            Later::Supports,
            "{cond}"
        );
    }
    // selector()：寛容な並びで捨てた選択子があれば偽
    for cond in ["selector(:is(:foo))", "selector(:where(a, :foo))"] {
        assert_eq!(fill(&format!("<style>@supports {cond} {{ rect {{ fill: red }} }}</style>{rect}")), green, "{cond}");
    }
    assert_ne!(fill(&format!("<style>@supports selector(:is(rect)) {{ rect {{ fill: red }} }}</style>{rect}")), green);
    // vector-effect の SVG 2 の 3 つは壊れた値（前の宣言が生きる）、display の -webkit- の 4 つは none でない
    let thick = |ve: &str| {
        let src = format!(
            "<style>rect {{ vector-effect: {ve} }}</style><rect x=\"2\" y=\"2\" width=\"9\" height=\"9\" transform=\"scale(3)\" fill=\"none\" stroke=\"black\" stroke-width=\"2\" vector-effect=\"non-scaling-stroke\"/>"
        );
        build(&svg(&src)).unwrap().nodes.as_slice().first().map(|n| n.flags & crate::tree::NON_SCALING != 0)
    };
    for ve in ["non-rotation", "fixed-position", "non-scaling-size"] {
        assert_eq!(thick(ve), Some(true), "{ve}");
    }
    assert_eq!(thick("none"), Some(false));
    for d in ["-webkit-box", "-webkit-inline-box", "-webkit-flex", "-webkit-inline-flex"] {
        let src = format!("<rect width=\"40\" height=\"40\" fill=\"red\" display=\"none\" style=\"display: {d}\"/>");
        assert_eq!(build(&svg(&src)).unwrap().nodes.len(), 1, "{d}");
    }
    for d in ["run-in", "ruby-base", "-webkit-grid"] {
        let src = format!("<rect width=\"40\" height=\"40\" fill=\"red\" display=\"none\" style=\"display: {d}\"/>");
        assert_eq!(build(&svg(&src)).unwrap().nodes.len(), 0, "{d}");
    }
}

/// 単位 3 の 11 回目のレビュー：媒体の問いの `selector()`・`@supports` の言葉の表と `::-webkit-*`・関数の擬似クラスの引数。
#[test]
fn unit3_round11() {
    let rect = "<rect class=\"a\" width=\"40\" height=\"40\" fill=\"green\"/>";
    let fill = |src: &str| {
        let t = build(&svg(src)).unwrap_or_else(|e| panic!("{src}: {e:?}"));
        t.nodes.as_slice().first().map(|n| n.fill)
    };
    let green = fill(rect);
    for q in ["@media selector(rect)", "@media (selector(rect))", "@media screen and (selector(rect))"] {
        assert_eq!(fill(&format!("<style>{q} {{ rect {{ fill: red }} }}</style>{rect}")), green, "{q}");
    }
    assert_eq!(fill(&format!("<style media=\"selector(rect)\">rect {{ fill: red }}</style>{rect}")), green);
    for cond in [
        "(alignment-baseline: text-bottom)",
        "(dominant-baseline: text-top)",
        "(dominant-baseline: text-bottom)",
        "(image-rendering: optimizeSpeed)",
        "(image-rendering: optimizeQuality)",
        "selector(:host())",
        "selector(::part())",
    ] {
        assert_eq!(fill(&format!("<style>@supports {cond} {{ rect {{ fill: red }} }}</style>{rect}")), green, "{cond}");
    }
    assert_eq!(
        not_yet(&format!("<style>@supports selector(::-webkit-foo) {{ rect {{ fill: red }} }}</style>{rect}")),
        Later::Supports
    );
    // 規則の中の引数の壊れた関数の擬似クラス・擬似要素は、規則ごと捨てる（Chrome と同じ）
    for sel in
        ["#zz :host()", "#zz ::part()", "#zz ::slotted(a b)", "#zz :state(a b)", "#zz :lang('en')", "#zz ::after:hover"]
    {
        assert_eq!(fill(&format!("<style>.a, {sel} {{ fill: red }}</style>{rect}")), green, "{sel}");
    }
    for sel in ["#zz ::-webkit-scrollbar:horizontal", "#zz :window-inactive", "#zz ::part(x):hover"] {
        assert_ne!(fill(&format!("<style>.a, {sel} {{ fill: red }}</style>{rect}")), green, "{sel}");
    }
}

/// 根の svg の display: none と偽の条件は描くことを止めない（Chrome と同じ。ADR-102。子の display: none は効く）。
#[test]
fn root_display_and_conditions_are_ignored() {
    let x = "xmlns=\"http://www.w3.org/2000/svg\" width=\"20\" height=\"20\"";
    for attrs in [
        "style=\"display:none\"",
        "display=\"none\"",
        "requiredExtensions=\"http://example.com/x\"",
        "systemLanguage=\"xx\"",
    ] {
        let t = build(&format!("<svg {x} {attrs}><rect width=\"10\" height=\"10\" fill=\"blue\"/></svg>")).unwrap();
        assert_eq!(t.nodes.len(), 1, "{attrs}");
    }
    let t = build(&format!("<svg {x}><style>svg {{ display: none }}</style><rect width=\"10\" height=\"10\"/></svg>"))
        .unwrap();
    assert_eq!(t.nodes.len(), 1);
    let t = build(&format!("<svg {x}><rect width=\"10\" height=\"10\" display=\"none\"/></svg>")).unwrap();
    assert_eq!(t.nodes.len(), 0);
}

/// 大きさを中身で決める文書：% は書いた幅・高さ（% は 100 に対する割合）、ない側は 100 で解き（usvg・Chrome と同じ。ADR-102）、
/// 根の変形の原点は既定だけ 0 0（書いた % は表示の領域で解く。usvg と同じ）。viewBox の幅か高さが 0 なら大きさは中身で決め、
/// 何も描かない（ADR-78 (7)）。
#[test]
fn content_sized_documents() {
    let size = |root: &str, body: &str| {
        let t = build(&format!("<svg xmlns=\"http://www.w3.org/2000/svg\" {root}>{body}</svg>")).unwrap();
        (t.size.width, t.size.height, t.nodes.len())
    };
    assert_eq!(size("width=\"40\"", "<rect width=\"50%\" height=\"30\"/>"), (20.0, 30.0, 1));
    assert_eq!(size("height=\"40\"", "<rect width=\"10\" height=\"50%\"/>"), (10.0, 20.0, 1));
    assert_eq!(size("width=\"30%\"", "<rect width=\"50%\" height=\"10\"/>"), (15.0, 10.0, 1));
    // 向きのない % は対角 √((40² + 100²) / 2) で解く（resvg の 8 × 8 と同じ半径）
    let r10 = 0.1 * ((40.0f64 * 40.0 + 100.0 * 100.0) / 2.0).sqrt();
    assert!((size("width=\"40\"", "<circle r=\"10%\" cx=\"10\" cy=\"10\"/>").0 - (10.0 + r10)).abs() < 1e-9);
    assert_eq!(size("", "<rect width=\"50%\" height=\"10\"/>"), (50.0, 10.0, 1));
    // 根の変形の原点：既定は 0 0、書いた % は 100 × 100 で解く
    let r = "<rect width=\"10\" height=\"10\"/>";
    assert_eq!(size("transform=\"scale(2)\"", r), (20.0, 20.0, 1));
    assert_eq!(size("transform=\"scale(2)\" style=\"transform-origin: 10% 10%\"", r), (10.0, 10.0, 1));
    assert_eq!(size("transform=\"scale(2)\" style=\"transform-origin: initial\"", r), (20.0, 20.0, 1));
    // 根の inherit も初期の値（単位 3 の 5 回目のレビュー）
    assert_eq!(size("transform=\"scale(2)\" style=\"transform-origin: inherit\"", r), (20.0, 20.0, 1));
    // viewBox の幅か高さが 0：大きさは中身、描かない。幾何に効かない NotYet（不透明度・混ぜ方・グラデーション）で断らない
    assert_eq!(size("viewBox=\"0 0 0 10\"", "<rect width=\"10\" height=\"30\"/>"), (10.0, 30.0, 0));
    for attrs in ["opacity=\"0.5\"", "style=\"mix-blend-mode: multiply\"", "fill=\"url(#g)\""] {
        let body = format!("<linearGradient id=\"g\"/><rect width=\"10\" height=\"30\" {attrs}/>");
        assert_eq!(size("viewBox=\"0 0 0 10\"", &body), (10.0, 30.0, 0), "{attrs}");
    }
}

/// 文脈の塗りの元が use の currentColor：描く要素（中身）の color で解く（Chrome と同じ。ADR-102）。
#[test]
fn context_paint_current_color_uses_the_drawn_element() {
    let t = build(&svg("<defs><rect id=\"r\" width=\"5\" height=\"5\" fill=\"context-fill\" color=\"blue\"/></defs>\
         <use href=\"#r\" fill=\"currentColor\" color=\"lime\"/>"))
    .unwrap();
    let n = t.nodes.as_slice().first().copied().unwrap();
    assert_eq!(n.fill, [0.0, 0.0, 255.0, 1.0]);
}

/// use の中身の影の木だけで当たる宣言（`d`・破線・数の多い宣言）も、宣言の鍵と見積もりに入る（ADR-114 (8)）。
#[test]
fn shadow_tree_declarations_fit_the_estimate() {
    // 文書の中では当たらない（参照先は 2 つ目の子）`:first-child` の `d` と破線：use の中身で描く
    let t =
        build(&svg("<style>path:first-child{d:path('M0 0 L50 0 L50 50 Z');stroke:red;stroke-dasharray:3 1}</style>\
         <defs><circle r=\"1\"/><path id=\"p\"/></defs><use href=\"#p\"/><use href=\"#p\" x=\"10\"/>"))
        .unwrap();
    let n = t.nodes.as_slice();
    assert_eq!(n.len(), 2);
    assert!(n[0].verbs[1] > 0, "{:?}", n[0].verbs);
    assert_eq!(n[0].verbs, n[1].verbs);
    assert!(n[0].dashes[1] > 0);
    // 影の木だけで当たる宣言の多い規則を、多くの use の中身に
    let decls: String = (0..120).map(|k| format!("stroke-width:{k};")).collect();
    let mut doc = format!(
        "<style>rect:only-child{{{decls}fill:url(#none) blue;d:path('M0 0 L1 1')}} g > rect:first-child{{stroke-dasharray:{}}}</style>\
         <defs><circle r=\"1\"/><rect id=\"r\" width=\"5\" height=\"5\"/><g id=\"g\"><circle r=\"1\"/><rect width=\"5\" height=\"5\"/></g></defs>",
        "1 2 ".repeat(300)
    );
    for _ in 0..300 {
        doc.push_str("<use href=\"#r\"/><use href=\"#g\"/>");
    }
    build(&svg(&doc)).unwrap();
    // 乱数の文書に、文脈で当たり方の変わる規則を足して
    let mut r = Rng(0x5eed_5ad0);
    let mut built = 0;
    for _ in 0..200 {
        let src = random_doc(&mut r).replacen(
            "<style>",
            "<style>g > .a:first-child{stroke-width:3;stroke-dasharray:4 1} :first-child{d:path('M0 0 L1 1 L2 0')} \
             symbol > ellipse:only-child{fill:url(#e1) red} g + rect{fill:context-fill}",
            1,
        );
        if build(&src).is_ok() {
            built += 1;
        }
    }
    assert!(built >= 30, "{built}");
}

/// 影の木だけで当たる参照（受け継ぐ塗りと受け継がない clip-path）も参照の辺と展開の数に入る（ADR-114 (8)）。
#[test]
fn shadow_tree_references_are_counted() {
    let opts = ParseOptions {
        limits: crate::limits::Limits { instances: 0, ..crate::limits::Limits::DEFAULT },
        ..ParseOptions::DEFAULT
    };
    let needed = |src: &str| -> u64 {
        let d = crate::doc::parse(src.as_bytes(), &opts, &Never).unwrap();
        match d.estimate_build(&crate::Resources::NONE, &Never) {
            Err(Error::Limit(l)) => l.needed,
            other => panic!("{other:?}"),
        }
    };
    let pat: String = "<rect width=\"1\" height=\"1\"/>".repeat(50);
    let body = |css: &str| {
        svg(&format!(
            "<style>{css}</style><defs><pattern id=\"p\" width=\"2\" height=\"2\">{pat}</pattern>\
             <clipPath id=\"c\">{pat}</clipPath><g id=\"g\"><circle r=\"1\"/><g><rect width=\"5\" height=\"5\"/>\
             <rect width=\"5\" height=\"5\"/></g></g></defs>{}",
            "<use href=\"#g\"/>".repeat(20)
        ))
    };
    let plain = needed(&body("rect{fill:blue}"));
    // 影の根の子の g（文書の中では当たらない `:first-child`）が塗りを受け継がせ、clip-path を持つ
    let fill = needed(&body("#g:first-child{fill:url(#p)}"));
    let clip = needed(&body("#g:only-child{clip-path:url(#c)}"));
    // 20 の use × 2 の rect × pattern の 50 の中身
    assert!(fill >= plain + 20 * 2 * 50, "{fill} {plain}");
    assert!(clip >= plain + 20 * 50, "{clip} {plain}");
    // 文書の中の同じ要素には当たらないので、文書の中で同じ規則を当てたものと同じくらい
    let doc_fill = needed(&body("#g{fill:url(#p)}"));
    assert!(fill >= doc_fill, "{fill} {doc_fill}");
}

/// 影の木だけで効く outline と、`outline: inherit` で受け継ぐ outline も、描かずに警告する（要素ごとに 1 度。単位 B の
/// 1 回目のレビュー）。
#[test]
fn box_warnings_cover_shadow_trees_and_inherit() {
    let count = |src: &str| {
        let text = svg(src);
        let d = crate::doc::parse(text.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
        d.report().warnings().filter(|w| w.kind == crate::report::WarningKind::IgnoredProperty).count()
    };
    assert_eq!(
        count(
            "<style>rect:first-child{outline:10px solid blue}</style><defs><circle r=\"0\"/><rect id=\"r\" width=\"5\" height=\"5\"/></defs><use href=\"#r\"/><use href=\"#r\"/>"
        ),
        1
    );
    assert_eq!(
        count("<g style=\"outline:2px solid red\"><rect width=\"5\" height=\"5\" style=\"outline:inherit\"/></g>"),
        2
    );
    assert_eq!(count("<g><rect width=\"5\" height=\"5\" style=\"outline:inherit\"/></g>"), 0);
    // 同じ要素の箱のプロパティが幾つあっても 1 度
    assert_eq!(
        count("<rect width=\"5\" height=\"5\" style=\"outline:1px solid red;outline-offset:2px;outline-color:blue\"/>"),
        1
    );
}

/// 言語の値が同じ use は影の根を共有し、属性から来た参照の並びは文脈ごとに作り直さない（use の数 × 部分木で読む段が
/// Limit にならない。単位 B の 1 回目のレビュー）。
#[test]
fn shadow_roots_share_languages_and_attribute_lists() {
    let rects = "<rect width=\"1\" height=\"1\" clip-path=\"url(#c)\"/>".repeat(300);
    let mut doc = format!(
        "<style>rect:lang(fr){{fill:blue}} defs > g > rect{{clip-path:none}}</style><defs><clipPath id=\"c\"><rect width=\"1\" height=\"1\"/></clipPath><g id=\"g\">{rects}</g></defs>"
    );
    for _ in 0..2000 {
        doc.push_str("<use href=\"#g\" xml:lang=\"fr\"/>");
    }
    let src = svg(&doc);
    let d = crate::doc::parse(src.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
    assert_eq!(d.styles.shadow.roots.len(), 1);
    // 値の違う言語は別の根
    let two = svg(
        "<style>rect:lang(fr){fill:blue}</style><defs><rect id=\"r\"/></defs><use href=\"#r\" xml:lang=\"fr\"/><use href=\"#r\" xml:lang=\"de\"/><use href=\"#r\" xml:lang=\"fr\"/>",
    );
    let d = crate::doc::parse(two.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
    assert_eq!(d.styles.shadow.roots.len(), 2);
}

/// 単位 B の 2 回目のレビュー：display: contents の要素の値を子の `inherit` が受け継ぐ・縦書きの論理の大きさは断る・
/// 表示の領域をまたぐ % の inherit は解けない・`rotate` の数 3 つの軸。
#[test]
fn unit_b_round2() {
    // contents の要素の不透明度と効果は自分には使わない（断らない）が、子の inherit は受け継ぐ
    build(&svg(
        "<g style=\"display:contents;opacity:.5;mix-blend-mode:multiply\"><rect width=\"5\" height=\"5\"/></g>",
    ))
    .unwrap();
    let t = build(&svg(
        "<g style=\"display:contents;opacity:.5\"><rect width=\"5\" height=\"5\" style=\"opacity:inherit\"/></g>",
    ))
    .unwrap();
    assert_eq!(t.nodes.as_slice()[0].fill[3], 0.5);
    let t = build(&svg(
        "<g style=\"display:contents;mix-blend-mode:multiply\"><rect width=\"5\" height=\"5\" style=\"mix-blend-mode:inherit\"/></g>",
    ))
    .unwrap();
    assert_eq!(t.groups.as_slice().len(), 1);
    assert_eq!(t.groups.as_slice()[0].blend, 1);
    assert!(shadows(
        "<g style=\"display:contents;filter:drop-shadow(1px 1px)\"><rect width=\"5\" height=\"5\" style=\"filter:inherit\"/></g>"
    ));
    // 縦書きの rect の論理の大きさ：幅は block-size、高さは inline-size と組む（属性の書き方も。M5 の単位 S）
    let g = "<g style=\"writing-mode:vertical-rl\"><rect width=\"9\" height=\"9\" style=\"inline-size:3px\"/></g>";
    assert_eq!(rect_size(g), (9.0, 3.0));
    let g = "<g writing-mode=\"tb\"><rect width=\"9\" height=\"9\" style=\"width:4px;block-size:3px\"/></g>";
    assert_eq!(rect_size(g), (3.0, 9.0));
    let t = build(&svg(
        "<g style=\"writing-mode:horizontal-tb\"><rect width=\"9\" height=\"9\" style=\"inline-size:3px\"/></g>",
    ))
    .unwrap();
    assert_eq!(t.nodes.as_slice().len(), 1);
    build(&svg("<g style=\"writing-mode:vertical-rl\"><rect width=\"9\" height=\"9\"/></g>")).unwrap();
    // translate の % の inherit は子の表示の領域で解き直す（入れ子の svg の 20% = 20、子は幅 50 の 20% = 10。Chrome は x 30。
    // 単位 B の 3 回目のレビュー）。3 次元の関数の % の inherit は解けない
    let t = build(&svg(
        "<svg width=\"50\" overflow=\"visible\" style=\"translate:20% 0\"><rect width=\"5\" height=\"5\" style=\"translate:inherit\"/></svg>",
    ))
    .unwrap();
    assert!((t.nodes.as_slice()[0].transform.e - 30.0).abs() < 1e-9, "{:?}", t.nodes.as_slice()[0].transform);
    let t =
        build(&svg("<g style=\"translate:25% 0\"><rect width=\"5\" height=\"5\" style=\"translate:inherit\"/></g>"))
            .unwrap();
    assert!((t.nodes.as_slice()[0].transform.e - 50.0).abs() < 1e-9, "{:?}", t.nodes.as_slice()[0].transform);
    assert_eq!(
        not_yet(
            "<svg width=\"50\" overflow=\"visible\" style=\"transform:translate3d(20%,0,0)\"><rect width=\"5\" height=\"5\" style=\"transform:inherit\"/></svg>"
        ),
        Later::TransformBox
    );
    build(&svg("<g style=\"translate:20px 0\"><rect width=\"5\" height=\"5\" style=\"translate:inherit\"/></g>"))
        .unwrap();
    // rotate: 0 0 1 180deg は回し、rotate: 0 は壊れた値（前の宣言のまま）
    let t = build(&svg("<rect width=\"5\" height=\"5\" style=\"rotate:0 0 1 180deg\"/>")).unwrap();
    assert!((t.nodes.as_slice()[0].transform.a + 1.0).abs() < 1e-9, "{:?}", t.nodes.as_slice()[0].transform);
    let t = build(&svg("<rect width=\"5\" height=\"5\" style=\"rotate:180deg;rotate:0\"/>")).unwrap();
    assert!((t.nodes.as_slice()[0].transform.a + 1.0).abs() < 1e-9);
    // :lang() のどれにも当たらない言語の use は言語なしと同じ影の根（言語の数だけ照らさない）
    let mut doc =
        String::from("<style>rect:lang(zz){fill:red}</style><defs><g id=\"g\"><rect width=\"1\" height=\"1\"/></g>");
    for k in 0..300 {
        doc.push_str(&format!("<use href=\"#g\" lang=\"l{k}\"/>"));
    }
    doc.push_str("</defs><use href=\"#g\" lang=\"zz\"/><use href=\"#g\"/>");
    let text = svg(&doc);
    let d = crate::doc::parse(text.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
    assert_eq!(d.styles.shadow.roots.len(), 2);
}

/// 単位 B の 3 回目のレビュー：contents の use の url の効果・writing-mode の別名・contents の条件と switch・論理の大きさの
/// inherit・`-webkit-transform-origin-x` など・根でない `-webkit-mask-box-image`。
#[test]
fn unit_b_round3() {
    // contents の use の url の効果は中身が inherit で受け継ぎうるので断る
    let clip = "<clipPath id=\"c\"><rect width=\"5\" height=\"5\"/></clipPath>";
    assert_eq!(
        not_yet(&format!(
            "<defs>{clip}<rect id=\"r\" width=\"9\" height=\"9\" style=\"clip-path:inherit\"/></defs><use href=\"#r\" style=\"display:contents\" clip-path=\"url(#c)\"/>"
        )),
        Later::Clip
    );
    // writing-mode の別名
    for decl in ["-webkit-writing-mode:vertical-rl", "-epub-writing-mode:vertical-lr"] {
        let g = format!("<g style=\"{decl}\"><rect width=\"9\" height=\"9\" style=\"inline-size:3px\"/></g>");
        assert_eq!(rect_size(&g), (9.0, 3.0), "{decl}");
    }
    let g = "<style>g{-webkit-writing-mode:vertical-rl}</style><g><rect width=\"9\" height=\"9\" style=\"inline-size:3px\"/></g>";
    assert_eq!(rect_size(g), (9.0, 3.0));
    // contents の要素の条件は子を隠さない。switch の子の contents は断る
    let t = build(&svg("<g style=\"display:contents\" systemLanguage=\"zz\"><rect width=\"5\" height=\"5\"/></g>"))
        .unwrap();
    assert_eq!(t.nodes.as_slice().len(), 1);
    let t = build(&svg("<g systemLanguage=\"zz\"><rect width=\"5\" height=\"5\"/></g>")).unwrap();
    assert_eq!(t.nodes.as_slice().len(), 0);
    assert_eq!(
        not_yet(
            "<switch><rect width=\"5\" height=\"5\"/><g style=\"display:contents\"><rect width=\"5\" height=\"5\"/></g></switch>"
        ),
        Later::DisplayContents
    );
    assert_eq!(
        not_yet(
            "<switch><g style=\"display:contents\"><rect width=\"5\" height=\"5\"/><rect width=\"6\" height=\"6\"/></g></switch>"
        ),
        Later::DisplayContents
    );
    // 祖先の論理の大きさを inherit で受け継ぐ（width: inherit も）
    for rect in ["style=\"inline-size:inherit\"", "style=\"width:inherit\""] {
        let t = build(&svg(&format!("<g style=\"inline-size:100px\"><rect height=\"100\" {rect}/></g>"))).unwrap();
        assert_eq!(t.nodes.as_slice().len(), 1, "{rect}");
        let b = t.nodes.as_slice()[0].bounds;
        assert!((b.x1 - b.x0 - 100.0).abs() < 1e-9, "{rect}：{b:?}");
    }
    // 縦書きの祖先の inline-size は高さ：height: inherit が受け継ぎ、width: inherit は auto（大きさのない rect）のまま
    let g = "<g style=\"writing-mode:vertical-rl;inline-size:100px\"><rect width=\"9\" style=\"height:inherit\"/></g>";
    assert_eq!(rect_size(g), (9.0, 100.0));
    let g = "<g style=\"writing-mode:vertical-rl;inline-size:100px\"><rect height=\"9\" style=\"width:inherit\"/></g>";
    assert_eq!(build(&svg(g)).unwrap().nodes.as_slice().len(), 0);
    // -webkit-transform-origin-x などは値を合わせないので、変形があれば断る
    assert_eq!(
        not_yet("<rect width=\"5\" height=\"5\" style=\"transform:rotate(90deg);-webkit-transform-origin-x:50px\"/>"),
        Later::TransformBox
    );
    build(&svg("<rect width=\"5\" height=\"5\" style=\"-webkit-transform-origin-x:50px\"/>")).unwrap();
    // 根でない要素の -webkit-mask-box-image は効かない（Chrome と同じ）
    let t = build(&svg(
        "<rect width=\"5\" height=\"5\" style=\"-webkit-mask-box-image:linear-gradient(black, transparent)\"/>",
    ))
    .unwrap();
    assert_eq!(t.nodes.as_slice().len(), 1);
    // 言語の値が違っても :lang() への当たり方が同じなら影の根を共有する
    let mut doc = String::from(
        "<style>rect:lang(fr){fill:red}</style><defs><g id=\"g\"><rect width=\"1\" height=\"1\"/></g></defs>",
    );
    for v in ["fr", "fr-CA", "FR", "fr-x-a", "de", "en"] {
        doc.push_str(&format!("<use href=\"#g\" lang=\"{v}\"/>"));
    }
    let text = svg(&doc);
    let d = crate::doc::parse(text.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
    assert_eq!(d.styles.shadow.roots.len(), 2);
}

/// 中身の 1 つ目の図形の幅と高さ。
fn rect_size(body: &str) -> (f64, f64) {
    let t = build(&svg(body)).unwrap();
    let b = t.nodes.as_slice().iter().find(|n| n.owner == 0).unwrap().bounds;
    (b.x1 - b.x0, b.y1 - b.y0)
}

/// 縦書きの幅と高さの組の勝ち（CSS Logical 1 §4。値は Chrome 159 の getBBox。ADR-115 (4)）：幅は `width` と `block-size`、高さは
/// `height` と `inline-size` を、強さと順で 1 つの組として決める。横書きの組の勝ち負けは関係しない。
#[test]
fn vertical_logical_sizes_cascade_with_physical() {
    let v = |sheet: &str, rect: &str| {
        rect_size(&format!(
            "<style>{sheet}</style><g style=\"writing-mode:vertical-lr\"><rect class=\"a\" {rect}/></g>"
        ))
    };
    // あとの宣言が勝つ。どちらの組でも負けた宣言は残らない
    assert_eq!(v("", "style=\"width:4px;height:5px;inline-size:6px;block-size:7px\""), (7.0, 6.0));
    assert_eq!(v("", "style=\"inline-size:6px;block-size:7px;width:4px;height:5px\""), (4.0, 5.0));
    // 横書きの組では inline-size に負ける width が、縦書きでは勝つ
    assert_eq!(v("", "height=\"8\" style=\"width:4px;inline-size:6px\""), (4.0, 6.0));
    // 別名は同じプロパティ
    assert_eq!(v("", "style=\"-webkit-logical-width:3px;inline-size:6px;-webkit-logical-height:2px\""), (2.0, 6.0));
    assert_eq!(v("", "style=\"inline-size:6px;-webkit-logical-width:3px;width:9px\""), (9.0, 3.0));
    // !important と詳細度
    assert_eq!(v(".a{block-size:3px!important}", "height=\"8\" style=\"width:4px\""), (3.0, 8.0));
    assert_eq!(v(".a{width:3px}rect{block-size:9px;inline-size:2px}", "height=\"8\""), (3.0, 2.0));
    // 全体の言葉と親の値
    assert_eq!(v("g{width:11px;inline-size:12px}", "style=\"block-size:inherit;inline-size:inherit\""), (11.0, 12.0));
    // 要素ごとに空にする（前の要素の物理の名前を引きずらない）
    let g = "<g style=\"writing-mode:vertical-lr\"><rect width=\"9\" height=\"9\"/><rect height=\"5\" style=\"inline-size:3px\"/></g>";
    assert_eq!(build(&svg(g)).unwrap().nodes.as_slice().len(), 1);
    // 入れ子の svg の論理の大きさは大きさの組に入らない（横書きと同じ）
    let g = "<g style=\"writing-mode:vertical-lr\"><svg width=\"50\" height=\"50\" style=\"inline-size:3px\"><rect width=\"9\" height=\"9\"/></svg></g>";
    assert_eq!(rect_size(g), (9.0, 9.0));
}

/// `vi`・`vb` は、長さを書いた要素自身の書字の向きで決まる：縦書きなら `vi` が高さ、`vb` が幅の割合（Chrome 159 の絵）。
#[test]
fn inline_units_follow_the_writing_mode() {
    // 500 × 300 の文書で、10vi は横書きなら 50、縦書きなら 30（10vb はその逆）
    let doc = |outer: &str, body: &str| {
        let head = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"500\" height=\"300\">";
        let t = build(&format!("{head}<g writing-mode=\"{outer}\">{body}</g></svg>")).unwrap();
        let n = t.nodes.as_slice().iter().find(|n| n.owner == 0).unwrap();
        [n.bounds.x0, n.bounds.x1 - n.bounds.x0, n.stroke_width]
    };
    let (v, h) = ("vertical-rl", "horizontal-tb");
    // （要素, 値の出る所：0 左の端・1 幅・2 線の太さ）。{} は単位、# は要素の書字の向き
    let cases = [
        ("<rect # x=\"10{}\" width=\"5\" height=\"5\"/>", 0),
        ("<rect # width=\"10{}\" height=\"5\"/>", 1),
        ("<rect # height=\"5\" style=\"width:10{}\"/>", 1),
        ("<rect # width=\"1em\" height=\"5\" style=\"font-size:10{}\"/>", 1),
        ("<rect # width=\"1lh\" height=\"5\" style=\"line-height:10{}\"/>", 1),
        ("<path # d=\"M0 0H9\" stroke=\"red\" style=\"stroke-width:10{}\"/>", 2),
        ("<rect # width=\"5\" height=\"5\" style=\"transform:translate(10{})\"/>", 0),
        ("<rect # width=\"5\" height=\"5\" style=\"translate:10{}\"/>", 0),
        ("<rect # x=\"-5\" width=\"5\" height=\"5\" style=\"transform:scale(-1,1);transform-origin:5{} 0\"/>", 0),
        ("<use # x=\"10{}\" href=\"#r\"/><defs><rect id=\"r\" width=\"5\" height=\"5\"/></defs>", 0),
    ];
    for (body, at) in cases {
        for (own, outer, vi, vb) in [(v, v, 30.0, 50.0), (v, h, 30.0, 50.0), (h, v, 50.0, 30.0)] {
            for (unit, want) in [("vi", vi), ("vb", vb), ("vw", 50.0), ("vh", 30.0)] {
                let body = body.replace("{}", unit).replace("# ", &format!("writing-mode=\"{own}\" "));
                assert_eq!(doc(outer, &body)[at], want, "{outer} {body}");
            }
        }
    }
}

/// 単位 B の 4 回目のレビュー：接頭辞つきの writing-mode の言葉・根の svg の論理の大きさ・contents の use の url の効果・
/// `-webkit-transform-origin-x` の全体の言葉・条件の偽の contents の use と入れ子の svg。
#[test]
fn unit_b_round4() {
    let r30 = "<rect width=\"100\" height=\"100\" style=\"inline-size:30px\"/>";
    // -webkit-writing-mode は Chrome の 3 つの言葉だけ（ほかは捨てて前の宣言のまま）
    for (style, want) in [
        ("writing-mode:vertical-rl;-webkit-writing-mode:lr", (100.0, 30.0)),
        ("writing-mode:vertical-rl;-epub-writing-mode:tb-rl", (100.0, 30.0)),
        ("-webkit-writing-mode:tb", (30.0, 100.0)),
        ("-webkit-writing-mode:vertical-lr", (100.0, 30.0)),
    ] {
        assert_eq!(rect_size(&format!("<g style=\"{style}\">{r30}</g>")), want, "{style}");
    }
    let sup = |q: &str| {
        let src = svg(&format!(
            "<style>@supports ({q}) {{ rect {{ fill: red }} }}</style><rect id=\"r\" width=\"5\" height=\"5\"/>"
        ));
        build(&src).unwrap().nodes.as_slice()[0].fill
    };
    assert_eq!(sup("-webkit-writing-mode: lr"), [0.0, 0.0, 0.0, 1.0]);
    assert_eq!(sup("-webkit-writing-mode: vertical-rl"), [255.0, 0.0, 0.0, 1.0]);
    // 根の svg の論理の大きさも子が受け継ぐ（根の幅の属性に勝つ）
    let src = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"100\" height=\"100\" style=\"inline-size:50px\"><rect height=\"100\" style=\"width:inherit\"/></svg>";
    let t = build(src).unwrap();
    let b = t.nodes.as_slice()[0].bounds;
    assert!((b.x1 - b.x0 - 50.0).abs() < 1e-9, "{b:?}");
    // contents の use の url の効果は、参照先が inherit で受け継がなければ効かない（断らない）
    let clip = "<clipPath id=\"c\"><rect width=\"5\" height=\"5\"/></clipPath>";
    let t = build(&svg(&format!(
        "<defs>{clip}<rect id=\"r\" width=\"9\" height=\"9\"/></defs><use href=\"#r\" style=\"display:contents\" clip-path=\"url(#c)\"/>"
    )))
    .unwrap();
    // 描く木の節は 1 つ（clipPath の型紙の節は数えない。ADR-123）
    assert_eq!(t.nodes.as_slice().iter().filter(|n| n.owner == 0).count(), 1);
    // 直接書いた -webkit-transform-origin-x は全体の言葉でも断る（inherit は親の成分、initial などは 50%。Chrome と同じ値を
    // 合わせない。5 回目のレビュー）。`all` が置いたものは transform-origin と同じなので断らない
    for word in ["inherit", "initial", "unset", "revert"] {
        assert_eq!(
            not_yet(&format!(
                "<g style=\"transform-origin:80px 0\"><rect width=\"5\" height=\"5\" style=\"transform:scale(.5);-webkit-transform-origin-x:{word}\"/></g>"
            )),
            Later::TransformBox,
            "{word}"
        );
    }
    build(&svg("<rect width=\"5\" height=\"5\" style=\"all:revert;transform:rotate(90deg)\"/>")).unwrap();
    let t = build(&svg(
        "<g style=\"transform-origin:80px 0\"><rect style=\"all:inherit;width:100px;height:100px;transform:scale(.5)\"/></g>",
    ))
    .unwrap();
    // 原点 80 で 0.5 倍：x は 40..90（Chrome と同じ）
    let b = t.nodes.as_slice()[0].bounds;
    assert!((b.x0 - 40.0).abs() < 1e-9 && (b.x1 - 90.0).abs() < 1e-9, "{b:?}");
    // 親の成分を all: inherit で受け継ぐ子も、親の原点が解けないので断る
    assert_eq!(
        not_yet(
            "<g style=\"-webkit-transform-origin-x:80px\"><rect width=\"5\" height=\"5\" style=\"all:inherit;transform:scale(.5)\"/></g>"
        ),
        Later::TransformBox
    );
    // 条件の偽の display: contents の use・入れ子の svg も子を描く
    let t = build(&svg(
        "<defs><rect id=\"r\" width=\"5\" height=\"5\"/></defs><use href=\"#r\" style=\"display:contents\" systemLanguage=\"zz\"/>\
         <svg style=\"display:contents\" requiredExtensions=\"urn:zz\"><rect width=\"6\" height=\"6\"/></svg>",
    ))
    .unwrap();
    assert_eq!(t.nodes.as_slice().len(), 2);
}

/// `revert` は SVG の既定の規則に戻し（根でない要素の transform-origin 0 0、入れ子の svg の overflow hidden）、既定の規則の
/// ないプロパティは unset と同じ。`:link`・`:any-link` はどれにも当てない（ADR-116）。
#[test]
fn revert_and_link_follow_chrome_images() {
    // transform-origin: revert は 0 0（unset なら 50% 50%）。0.5 倍で x 0..50
    let t = build(&svg("<rect width=\"100\" height=\"100\" style=\"transform:scale(.5);transform-origin:revert\"/>"))
        .unwrap();
    let b = t.nodes.as_slice()[0].bounds;
    assert!(b.x0.abs() < 1e-9 && (b.x1 - 50.0).abs() < 1e-9, "{b:?}");
    let t = build(&svg("<rect width=\"100\" height=\"100\" style=\"transform:scale(.5);transform-origin:unset\"/>"))
        .unwrap();
    assert!((t.nodes.as_slice()[0].bounds.x0 - 25.0).abs() < 1e-9);
    // 入れ子の svg の overflow: revert は hidden（切る。C6）。unset は visible
    for doc in [
        "<svg width=\"5\" height=\"5\" style=\"overflow:visible;overflow:revert\"><rect width=\"9\" height=\"9\"/></svg>",
        "<svg width=\"5\" height=\"5\" overflow=\"visible\" style=\"overflow:revert\"><rect width=\"9\" height=\"9\"/></svg>",
    ] {
        let p = pixel_at(&svg(doc));
        assert_eq!((p(2, 2)[3], p(7, 7)[3]), (255, 0), "{doc}");
    }
    build(&svg("<svg width=\"50\" style=\"overflow:unset\"><rect width=\"9\" height=\"9\"/></svg>")).unwrap();
    // 既定の規則のないプロパティは unset と同じ（fill は受け継ぐ）。提示の属性にも勝つ
    let t = build(&svg("<g fill=\"blue\"><rect width=\"5\" height=\"5\" fill=\"red\" style=\"fill:revert\"/></g>"))
        .unwrap();
    assert_eq!(t.nodes.as_slice()[0].fill, [0.0, 0.0, 255.0, 1.0]);
    // all: revert も同じ
    let t = build(&svg(
        "<rect width=\"100\" height=\"100\" style=\"transform:scale(.5);all:revert;transform:scale(.5)\"/>",
    ))
    .unwrap();
    assert!(t.nodes.as_slice().is_empty() || t.nodes.as_slice()[0].bounds.x0.abs() < 1e-9);
    // :link・:any-link は当てない
    let t = build(&svg("<style>:link > rect, :any-link > rect{fill:red} a:not(:link) > rect{stroke:blue}</style><a href=\"#x\"><rect width=\"5\" height=\"5\"/></a>")).unwrap();
    assert_eq!(t.nodes.as_slice()[0].fill, [0.0, 0.0, 0.0, 1.0]);
    assert_eq!(t.nodes.as_slice()[0].stroke, [0.0, 0.0, 255.0, 1.0]);
}

/// 描いた画素（RGBA8 乗算済み）。
fn pixel_at(src: &str) -> impl Fn(u32, u32) -> [u8; 4] + use<> {
    use crate::pixmap::PixmapMut;
    use crate::plan::RenderOptions;
    let t = build(src).unwrap();
    let plan = t.plan(&RenderOptions::DEFAULT, &Never).unwrap();
    let (w, h) = (plan.pixel_size().width, plan.pixel_size().height);
    let mut px = vec![0u8; (w * h * 4) as usize];
    plan.render(&mut PixmapMut::new(&mut px, w, h, (w * 4) as usize).unwrap(), &Never).unwrap();
    move |x, y| {
        let i = ((y * w + x) * 4) as usize;
        [px[i], px[i + 1], px[i + 2], px[i + 3]]
    }
}

/// C1：群の不透明度・混ぜ方・隔て（単位 A の照らしの値。ADR-114・ADR-117）。
#[test]
fn layers_follow_chrome() {
    // g の opacity .5 で α 128、入れ子の .5 × .5 で 64（1 つの節なので α に掛ける）
    let p = pixel_at(&svg("<g opacity=\".5\"><rect width=\"40\" height=\"40\" fill=\"#00ff00\"/></g>"));
    assert_eq!(p(20, 20), [0, 128, 0, 128]);
    let p = pixel_at(&svg(
        "<g opacity=\".5\"><g opacity=\".5\"><rect width=\"40\" height=\"40\" fill=\"#00ff00\"/></g></g>",
    ));
    assert_eq!(p(20, 20), [0, 64, 0, 64]);
    // 重なる 2 つの円の g の opacity は層：重なりも 1 度
    let p = pixel_at(&svg(
        "<g opacity=\".5\"><circle cx=\"40\" cy=\"50\" r=\"25\" fill=\"#00ff00\"/><circle cx=\"60\" cy=\"50\" r=\"25\" fill=\"#0000ff\"/></g>",
    ));
    assert_eq!(p(50, 50), [0, 0, 128, 128]);
    assert_eq!(p(25, 50), [0, 128, 0, 128]);
    // 塗りと線のあるパスの opacity は層（線の内側は線だけの色）
    let p = pixel_at(&svg(
        "<rect x=\"20\" y=\"20\" width=\"60\" height=\"60\" fill=\"#00ff00\" stroke=\"#0000ff\" stroke-width=\"20\" opacity=\".5\"/>",
    ));
    assert_eq!(p(25, 50), [0, 0, 128, 128]);
    assert_eq!(p(50, 50), [0, 128, 0, 128]);
    // multiply：赤 × 緑 = 黒。隔てた群の中では地にならない
    let p = pixel_at(&svg(
        "<rect width=\"100\" height=\"100\" fill=\"red\"/><rect width=\"100\" height=\"100\" fill=\"#00ff00\" style=\"mix-blend-mode:multiply\"/>",
    ));
    assert_eq!(p(50, 50), [0, 0, 0, 255]);
    let p = pixel_at(&svg(
        "<rect width=\"100\" height=\"100\" fill=\"red\"/><g style=\"isolation:isolate\"><rect width=\"100\" height=\"100\" fill=\"#00ff00\" style=\"mix-blend-mode:multiply\"/></g>",
    ));
    assert_eq!(p(50, 50), [0, 255, 0, 255]);
    // isolation は属性としては読まない（Chrome と同じ。ADR-119 (1)）
    let p = pixel_at(&svg(
        "<rect width=\"100\" height=\"100\" fill=\"red\"/><g isolation=\"isolate\"><rect width=\"100\" height=\"100\" fill=\"#00ff00\" style=\"mix-blend-mode:multiply\"/></g>",
    ));
    assert_eq!(p(50, 50), [0, 0, 0, 255]);
    // transform の g は隔てない
    let p = pixel_at(&svg(
        "<rect width=\"100\" height=\"100\" fill=\"red\"/><g transform=\"translate(0 0)\"><rect width=\"100\" height=\"100\" fill=\"#00ff00\" style=\"mix-blend-mode:multiply\"/></g>",
    ));
    assert_eq!(p(50, 50), [0, 0, 0, 255]);
    // 根の背景は混ぜ方の地にしない
    let p = pixel_at(&svg(
        "<style>svg{background-color:#ff0000}</style><rect width=\"100\" height=\"100\" fill=\"#00ff00\" style=\"mix-blend-mode:multiply\"/>",
    ));
    assert_eq!(p(50, 50), [0, 255, 0, 255]);
    // 根の要素の混ぜ方は背景を地にする（根の svg の群が背景に重なる）。中の混ぜ方は根の群の中だけ
    let p = pixel_at(&svg(
        "<style>svg{background-color:#ff0000;mix-blend-mode:multiply}</style><rect width=\"50\" height=\"100\" fill=\"#00ff00\"/><rect x=\"50\" width=\"50\" height=\"100\" fill=\"#00ff00\" style=\"mix-blend-mode:multiply\"/>",
    ));
    assert_eq!(p(25, 50), [0, 0, 0, 255]);
    assert_eq!(p(75, 50), [0, 0, 0, 255]);
    let p = pixel_at(&svg(
        "<style>svg{background-color:#ff0000;opacity:.5}</style><rect width=\"100\" height=\"100\" fill=\"#00ff00\" style=\"mix-blend-mode:multiply\"/>",
    ));
    // Chrome の値（normal の層の不透明度の重ね方。ADR-121 (3)）
    assert_eq!(p(50, 50), [126, 128, 0, 255]);
    // α に畳むのは Chrome が畳む形（層・描く命令 1 つ・層を下ろす）だけ（C1 のレビュー 2 回目の Chrome の値。白の地に黒：
    // 層なら 179 × 179 → 126 で 129、畳めば .49 → 125 で 130）
    let white = |body: &str| pixel_at(&svg(&format!("<rect width=\"100\" height=\"100\" fill=\"#fff\"/>{body}")));
    let r = "<rect width=\"100\" height=\"100\"/>";
    let r7 = "<rect width=\"100\" height=\"100\" fill-opacity=\".7\"/>";
    // 入れ子の opacity：内は畳み、外は層のまま
    assert_eq!(white(&format!("<g opacity=\".7\"><g opacity=\".7\">{r}</g></g>"))(50, 50)[0], 129);
    // 節や途中の要素に変形があれば畳まない
    let shifted = "<rect width=\"100\" height=\"100\" fill-opacity=\".7\" transform=\"translate(1 0)\"/>";
    assert_eq!(white(&format!("<g opacity=\".7\">{shifted}</g>"))(50, 50)[0], 129);
    assert_eq!(white(&format!("<g opacity=\".7\"><g transform=\"translate(1 0)\">{r7}</g></g>"))(50, 50)[0], 129);
    // 隔てと不透明度の群・use の x・y は畳む
    assert_eq!(white(&format!("<g style=\"isolation:isolate\" opacity=\".7\">{r7}</g>"))(50, 50)[0], 130);
    assert_eq!(white(&format!("<g opacity=\".7\" transform=\"translate(1 0)\">{r7}</g>"))(50, 50)[0], 130);
    assert_eq!(
        white(
            "<defs><rect id=\"q\" width=\"100\" height=\"100\" fill-opacity=\".7\"/></defs><use href=\"#q\" x=\"1\" opacity=\".7\"/>"
        )(50, 50)[0],
        130
    );
    // Chrome が層にしない子の群（隔てだけ・中身のない群・塗らない中身・節自身の隔て）は外の群の畳み込みを止めない
    // （ADR-120 (1)。C1 のレビュー 3 回目の Chrome の値）
    assert_eq!(white(&format!("<g opacity=\".7\"><g style=\"isolation:isolate\">{r7}</g></g>"))(50, 50)[0], 130);
    assert_eq!(white(&format!("<g opacity=\".7\">{r7}<g opacity=\".5\"/></g>"))(50, 50)[0], 130);
    assert_eq!(
        white(&format!(
            "<g opacity=\".7\">{r7}<g opacity=\".5\"><rect width=\"9\" height=\"9\" fill=\"none\"/></g></g>"
        ))(50, 50)[0],
        130
    );
    let r7i = "<rect width=\"100\" height=\"100\" fill-opacity=\".7\" style=\"isolation:isolate\"/>";
    assert_eq!(white(&format!("<g opacity=\".7\">{r7i}</g>"))(50, 50)[0], 130);
    // 表示の領域を作る要素の群は、自分の表示の領域の変形ごと畳む（ADR-120 (2)）
    let p = pixel_at(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"100\" height=\"100\" viewBox=\"0 0 50 50\" opacity=\".7\"><rect width=\"50\" height=\"50\" fill-opacity=\".7\"/></svg>",
    );
    assert_eq!(p(50, 50), [0, 0, 0, 125]);
    assert_eq!(white(&format!("<svg opacity=\".7\" overflow=\"visible\" x=\"1\">{r7}</svg>"))(50, 50)[0], 130);
    let sym = |own: &str, at_use: &str| {
        white(&format!(
            "<defs><symbol id=\"s\" viewBox=\"0 0 50 50\" overflow=\"visible\" {own}><rect width=\"50\" height=\"50\" fill-opacity=\".7\"/></symbol></defs><use href=\"#s\" width=\"100\" height=\"100\" {at_use}/>"
        ))(50, 50)[0]
    };
    assert_eq!(sym("opacity=\".7\"", ""), 130);
    // use の opacity と symbol の viewBox の組は層のまま（Chrome 129）
    assert_eq!(sym("", "opacity=\".7\""), 129);
    // 隔ての層は様式で決まる：部分木に混ぜ方の要素があれば（塗らない・hidden・空の g でも）層にし、外の群は畳まない。
    // display: none の要素と、群を作った要素の中の混ぜ方は数えない（ADR-121 (1)。C1 のレビュー 4 回目の Chrome の値）
    let iso = |extra: &str| {
        white(&format!("<g opacity=\".7\"><g style=\"isolation:isolate\">{r7}{extra}</g></g>"))(50, 50)[0]
    };
    assert_eq!(iso("<g style=\"mix-blend-mode:multiply\"/>"), 129);
    assert_eq!(iso("<rect width=\"9\" height=\"9\" fill=\"none\" style=\"mix-blend-mode:multiply\"/>"), 129);
    assert_eq!(iso("<rect width=\"9\" height=\"9\" visibility=\"hidden\" style=\"mix-blend-mode:multiply\"/>"), 129);
    assert_eq!(iso("<g><rect width=\"9\" height=\"9\" fill=\"none\" style=\"mix-blend-mode:multiply\"/></g>"), 129);
    assert_eq!(iso("<rect width=\"9\" height=\"9\" display=\"none\" style=\"mix-blend-mode:multiply\"/>"), 130);
    assert_eq!(iso("<g opacity=\".5\"><g style=\"mix-blend-mode:multiply\"/></g>"), 130);
    // 根の要素の不透明度はいつも層（ADR-121 (2)）：白の地で 129、透明の地で .7 × .7 は 125、.1 × .1 は 2
    let root = |attrs: &str, fo: &str| {
        pixel_at(&format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"100\" height=\"100\" {attrs}><rect width=\"100\" height=\"100\" fill-opacity=\"{fo}\"/></svg>"
        ))(50, 50)
    };
    assert_eq!(root("style=\"background:#fff\" opacity=\".7\"", ".7")[0], 129);
    assert_eq!(root("viewBox=\"0 0 50 50\" style=\"background:#fff\" opacity=\".7\"", ".7")[0], 129);
    assert_eq!(root("opacity=\".7\"", ".7"), [0, 0, 0, 125]);
    assert_eq!(root("opacity=\".1\"", ".1"), [0, 0, 0, 2]);
    // 様式だけの混ぜ方（中身のない混ぜ方の要素）でも、隔ての群と根は層に描く（ADR-122 (1)。C1 のレビュー 5 回目の Chrome の
    // 値。半透明の 2 つの塗りが重なると、層に描くかで 1 違う）
    let two = "<rect width=\"100\" height=\"100\" fill=\"#0ac8fa\" fill-opacity=\".5\"/><rect width=\"100\" height=\"100\" fill=\"#f00\" fill-opacity=\".5\"/>";
    let mb = "<g style=\"mix-blend-mode:multiply\"/>";
    let p = pixel_at(&svg(&format!(
        "<rect width=\"100\" height=\"100\" fill=\"#c86432\"/><g style=\"isolation:isolate\">{two}{mb}</g>"
    )));
    assert_eq!(p(50, 50), [179, 75, 74, 255]);
    let p = pixel_at(&format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"100\" height=\"100\" style=\"background:#c86432\">{two}{mb}</svg>"
    ));
    assert_eq!(p(50, 50), [179, 75, 74, 255]);
    // 入れ子の層と根の不透明度（C1 のレビュー 5 回目の Chrome の値）
    let p = white(
        "<g opacity=\".6\"><rect width=\"100\" height=\"100\" fill=\"#c86432\" fill-opacity=\".5\"/><g opacity=\".3\"><rect width=\"100\" height=\"100\" fill=\"#0ac8fa\" fill-opacity=\".8\"/><rect width=\"1\" height=\"1\"/></g></g>",
    );
    assert_eq!(p(50, 50), [206, 211, 206, 255]);
    let p = white(
        "<g opacity=\".9\"><g opacity=\".8\"><g opacity=\".7\"><rect width=\"100\" height=\"100\" fill=\"#0ac8fa\" fill-opacity=\".8\"/><rect width=\"1\" height=\"1\"/></g><rect width=\"1\" height=\"1\"/></g><rect width=\"1\" height=\"1\"/></g>",
    );
    assert_eq!(p(50, 50), [156, 232, 253, 255]);
    let p = pixel_at(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"100\" height=\"100\" style=\"opacity:.3;background:#c86432\"><rect width=\"100\" height=\"100\" fill=\"#0ac8fa\" fill-opacity=\".6\"/></svg>",
    );
    assert_eq!(p(50, 50), [165, 118, 86, 255]);
    let p = pixel_at(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"100\" height=\"100\" opacity=\".5\"><rect width=\"100\" height=\"100\" fill=\"#0ac8fa\" fill-opacity=\".3\"/></svg>",
    );
    assert_eq!(p(50, 50)[3], 38);
    // 既知の差（ADR-122 (2)）：描く木に入らない要素（defs などの中・逆にできない変形・大きさ 0 の svg）の混ぜ方は数えない
    // （Chrome は 129）
    assert_eq!(iso("<defs><rect width=\"9\" height=\"9\" style=\"mix-blend-mode:multiply\"/></defs>"), 130);
    // non-scaling-stroke の線だけの節は畳まない（Chrome は線の記録の中で変形を掛け直す）
    let ns = "<rect x=\"20\" y=\"20\" width=\"60\" height=\"60\" fill=\"none\" stroke=\"#000\" stroke-opacity=\".7\" stroke-width=\"20\" vector-effect=\"non-scaling-stroke\"/>";
    assert_eq!(white(&format!("<g opacity=\".7\">{ns}</g>"))(20, 50)[0], 129);
    // 不透明度 0 の群は何も描かない
    let p = pixel_at(&svg(
        "<g opacity=\"0\"><rect width=\"40\" height=\"40\" fill=\"#00ff00\"/><rect width=\"9\" height=\"9\"/></g>",
    ));
    assert_eq!(p(5, 5), [0, 0, 0, 0]);
}

/// 層の勘定の端（C1 の 1 回目のレビュー）：範囲の外の群・中身のない層・小さな範囲・群の多い文書・隔てだけの群の長い入れ子で、
/// 見積もりが通れば計画と描く段が断らず、範囲の見積もり ≤ 全体の見積もり（`fuzzing::render_ops` の確かめ）。
#[test]
fn layer_accounting_edges() {
    let mut docs = vec![
        // キャンバスの外の群が 1 つだけ（計画の群の置き場）
        svg(
            "<style>svg{background:#fff}</style><g opacity=\".5\"><circle cx=\"300\" cy=\"300\" r=\"20\" fill=\"red\"/><circle cx=\"320\" cy=\"300\" r=\"20\" fill=\"blue\"/></g>",
        ),
        // 群が畳まれて表が空になり、深さの上限だけが残る（見積もりの段の層の並びも計画の見張りが数える。生成器が見つけた）
        svg("<line x2=\"50\" y2=\"50\" stroke=\"red\" visibility=\"hidden\" style=\"mix-blend-mode:hue\"/>"),
        // 入れ子の群の中のキャンバスの外の節（全体の見積もりと範囲の見積もりの層の項目の手間）
        svg(
            "<g opacity=\".5\"><g opacity=\".5\"><rect x=\"-50\" width=\"5\" height=\"5\" fill=\"red\" stroke=\"blue\"/></g></g>",
        ),
    ];
    // 範囲の外の層の項目が 100 個
    docs.push(svg(
        &"<g opacity=\".5\"><rect x=\"-50\" width=\"5\" height=\"5\" fill=\"red\" stroke=\"blue\"/></g>".repeat(100)
    ));
    // 隔てだけの群の 60 段の入れ子を use で 200 回（層にしない群もカーソルがなめる）
    let mut chain = String::from("<defs><g id=\"a\">");
    chain.push_str(&"<g style=\"isolation:isolate\">".repeat(60));
    chain.push_str("<g opacity=\".5\"><rect x=\"-50\" width=\"5\" height=\"5\" fill=\"red\" stroke=\"blue\"/></g>");
    chain.push_str(&"</g>".repeat(60));
    chain.push_str("</g></defs>");
    chain.push_str(&"<use href=\"#a\"/>".repeat(200));
    docs.push(svg(&chain));
    // 小さなアイコンの群を 900 個並べた大きな文書（タイルの範囲）
    let mut grid = String::from("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"600\" height=\"600\">");
    for k in 0..900 {
        let (x, y) = ((k % 30) * 20, (k / 30) * 20);
        grid.push_str(&format!(
            "<g opacity=\".8\" transform=\"translate({x} {y})\"><circle cx=\"10\" cy=\"10\" r=\"7\" fill=\"#08f\"/><path d=\"M3 3L17 17\" stroke=\"#000\"/></g>"
        ));
    }
    grid.push_str("</svg>");
    docs.push(grid);
    for doc in &docs {
        for head in
            [[0u8, 0, 0, 0], [8, 0, 0, 0], [8, 128, 128, 0x33], [8, 255, 255, 0xff], [8, 64, 200, 0xf0], [2, 9, 9, 9]]
        {
            let mut data = head.to_vec();
            data.extend_from_slice(doc.as_bytes());
            let out = crate::fuzzing::render_ops(&data);
            assert_eq!(out.check, crate::fuzzing::Check::Ok, "{} {head:?}", doc.get(..200).unwrap_or(doc));
        }
        // 既定の上限で、計画と描く手間の上限を見積もりちょうどにしても計画と全体の描画が通り（FR-OUT-06）、小さな範囲の
        // 描画も範囲の見積もりの内で全体の切り出しと同じ
        use crate::plan::RenderOptions;
        use crate::{PixelRect, PixmapMut};
        let t = build(doc).unwrap();
        let est = t.estimate(&RenderOptions::DEFAULT, &Never).unwrap();
        let mut limits = RenderOptions::DEFAULT.limits;
        limits.plan_work = est.plan.work;
        limits.render_work = est.render.work;
        let opts = RenderOptions { limits, ..RenderOptions::DEFAULT };
        let plan = t.plan(&opts, &Never).unwrap();
        let (w, h) = (plan.width, plan.height);
        let mut full = vec![0u8; (w * h * 4) as usize];
        plan.render(&mut PixmapMut::new(&mut full, w, h, (w * 4) as usize).unwrap(), &Never).unwrap();
        for (x, y, rw, rh) in [(0, 0, 1, 1), (7, 3, 16, 16), (w - 16, h - 16, 16, 16), (0, 0, w, 1), (40, 40, 3, 50)] {
            let rect = PixelRect { x, y, width: rw.min(w - x), height: rh.min(h - y) };
            let mut px = vec![0u8; (rect.width * rect.height * 4) as usize];
            let mut out = PixmapMut::new(&mut px, rect.width, rect.height, (rect.width * 4) as usize).unwrap();
            plan.render_region(rect, &mut out, &Never).unwrap();
            for yy in 0..rect.height {
                let a = ((yy * rect.width) * 4) as usize;
                let b = (((rect.y + yy) * w + rect.x) * 4) as usize;
                let n = (rect.width * 4) as usize;
                assert_eq!(&px[a..a + n], &full[b..b + n], "{rect:?}");
            }
        }
    }
}

/// 層のある文書で、範囲の描画が全体の切り出しと同じで、見積もり ≥ 実際（`fuzzing::render_ops` の確かめ）。
#[test]
fn layered_documents_pass_render_checks() {
    let docs = [
        "<g opacity=\".5\"><circle cx=\"40\" cy=\"50\" r=\"25\" fill=\"#00ff00\"/><circle cx=\"60\" cy=\"50\" r=\"25\" fill=\"#0000ff\"/></g>",
        "<rect width=\"100\" height=\"100\" fill=\"#f80\"/><g opacity=\".7\" style=\"mix-blend-mode:screen\"><rect x=\"10\" width=\"50\" height=\"90\" fill=\"#08f\" stroke=\"#000\" stroke-width=\"7\"/><g style=\"mix-blend-mode:hue\"><circle cx=\"60\" cy=\"40\" r=\"30\" fill=\"#c4f\" fill-opacity=\".6\"/></g></g>",
        "<style>svg{background-color:#123}</style><g style=\"isolation:isolate\"><rect width=\"60\" height=\"60\" fill=\"#ff0\"/><rect x=\"30\" y=\"30\" width=\"60\" height=\"60\" fill=\"#0ff\" style=\"mix-blend-mode:difference\"/></g><rect x=\"5\" y=\"70\" width=\"90\" height=\"20\" fill=\"#f0f\" style=\"mix-blend-mode:plus-lighter\"/>",
        "<defs><g id=\"u\" opacity=\".5\"><rect width=\"30\" height=\"30\" fill=\"red\" stroke=\"blue\" stroke-width=\"4\"/></g></defs><use href=\"#u\"/><use href=\"#u\" x=\"40\" y=\"40\" opacity=\".5\"/>",
        "<g opacity=\".5\" style=\"mix-blend-mode:multiply\"><g style=\"all:inherit\"><g style=\"all:inherit\"><rect width=\"50\" height=\"50\" fill=\"red\"/><rect x=\"30\" y=\"30\" width=\"50\" height=\"50\" fill=\"blue\"/></g></g></g>",
        "<style>svg{background-color:#8cf;mix-blend-mode:color-dodge}</style><rect width=\"60\" height=\"60\" fill=\"#f80\"/><rect x=\"30\" y=\"30\" width=\"60\" height=\"60\" fill=\"#0aa\" style=\"mix-blend-mode:multiply\"/>",
    ];
    let mut reached = 0;
    for doc in docs {
        for head in [[0u8, 0, 0, 0], [1, 1, 2, 3], [2, 5, 7, 1], [3, 2, 0, 9]] {
            let mut data = head.to_vec();
            data.extend_from_slice(svg(doc).as_bytes());
            let out = crate::fuzzing::render_ops(&data);
            assert_eq!(out.check, crate::fuzzing::Check::Ok, "{doc} {head:?}");
            reached += usize::from(out.reached);
        }
    }
    assert!(reached >= 12, "{reached}");
}

/// clipPath と mask の値（Chrome と同じ形。ADR-114・ADR-123）。
#[test]
fn clip_and_mask_follow_chrome() {
    let c = |body: &str| pixel_at(&svg(body));
    // 半分を切る
    let p = c(
        "<clipPath id=\"c\"><rect width=\"50\" height=\"100\"/></clipPath><rect width=\"100\" height=\"100\" fill=\"red\" clip-path=\"url(#c)\"/>",
    );
    assert_eq!((p(25, 50), p(75, 50)), ([255, 0, 0, 255], [0, 0, 0, 0]));
    // x = 50.5 で接する 2 つの子の継ぎ目は α 255（和の型）、子が 43 なら 1 − (1 − a)(1 − b) で 192（128 と 128。照らしの
    // clip-seam-43 で Chrome と全画素が同じ）
    let seam = "<rect width=\"50.5\" height=\"100\"/><rect x=\"50.5\" width=\"49.5\" height=\"100\"/>";
    let p = c(&format!(
        "<clipPath id=\"c\">{seam}</clipPath><rect width=\"100\" height=\"100\" fill=\"#00f\" clip-path=\"url(#c)\"/>"
    ));
    assert_eq!(p(50, 50), [0, 0, 255, 255]);
    let many = "<rect x=\"200\" width=\"1\" height=\"1\"/>".repeat(41);
    let p = c(&format!(
        "<clipPath id=\"c\">{seam}{many}</clipPath><rect width=\"100\" height=\"100\" fill=\"#00f\" clip-path=\"url(#c)\"/>"
    ));
    assert_eq!(p(50, 50)[3], 192);
    // clipPath の要素自身の clip-path は掛け合わせる（左の半分 ∩ 上の半分）
    let p = c(
        "<clipPath id=\"a\"><rect width=\"100\" height=\"50\"/></clipPath><clipPath id=\"c\" clip-path=\"url(#a)\"><rect width=\"50\" height=\"100\"/></clipPath><rect width=\"100\" height=\"100\" fill=\"red\" clip-path=\"url(#c)\"/>",
    );
    assert_eq!((p(25, 25), p(25, 75), p(75, 25)), ([255, 0, 0, 255], [0, 0, 0, 0], [0, 0, 0, 0]));
    // objectBoundingBox と clipPath の変形（箱の外で掛ける）
    let p = c(
        "<clipPath id=\"c\" clipPathUnits=\"objectBoundingBox\" transform=\"translate(10 0)\"><rect width=\".5\" height=\"1\"/></clipPath><rect x=\"20\" width=\"60\" height=\"100\" fill=\"red\" clip-path=\"url(#c)\"/>",
    );
    assert_eq!((p(45, 50), p(65, 50)), ([255, 0, 0, 255], [0, 0, 0, 0]));
    // display: none の clipPath は参照がないのと同じ。clipPath の条件は見ない
    let p = c(
        "<clipPath id=\"c\" display=\"none\"><rect width=\"5\" height=\"5\"/></clipPath><rect width=\"100\" height=\"100\" fill=\"red\" clip-path=\"url(#c)\"/>",
    );
    assert_eq!(p(50, 50), [255, 0, 0, 255]);
    let p = c(
        "<clipPath id=\"c\" systemLanguage=\"xx\"><rect width=\"5\" height=\"5\"/></clipPath><rect width=\"100\" height=\"100\" fill=\"red\" clip-path=\"url(#c)\"/>",
    );
    assert_eq!(p(50, 50), [0, 0, 0, 0]);
    // mask：輝度（灰 #808080 で 128）・linearRGB（55）・alpha（fill-opacity .5 で 128）
    let mask = |attrs: &str, fill: &str| {
        c(&format!(
            "<mask id=\"m\" {attrs}><rect width=\"100\" height=\"100\" {fill}/></mask><rect width=\"100\" height=\"100\" fill=\"#00f\" mask=\"url(#m)\"/>"
        ))(50, 50)
    };
    assert_eq!(mask("", "fill=\"#808080\""), [0, 0, 128, 128]);
    assert_eq!(mask("color-interpolation=\"linearRGB\"", "fill=\"#808080\""), [0, 0, 55, 55]);
    assert_eq!(mask("style=\"mask-type:alpha\"", "fill-opacity=\".5\""), [0, 0, 128, 128]);
    // mask の領域は画素の中心で切る（userSpaceOnUse の x = 49.6：画素 49 の中心 49.5 は外）
    let p = c(
        "<mask id=\"m\" maskUnits=\"userSpaceOnUse\" x=\"49.6\" y=\"0\" width=\"100\" height=\"100\"><rect width=\"100\" height=\"100\" fill=\"#fff\"/></mask><rect width=\"100\" height=\"100\" fill=\"#00f\" mask=\"url(#m)\"/>",
    );
    assert_eq!((p(49, 50), p(50, 50)), ([0, 0, 0, 0], [0, 0, 255, 255]));
    // mask の中身が要素より広くても、層の最後の行まで掛ける（塗りの区間を層の矩形で切る。変異の試験が見つけた）
    let p = c(
        "<mask id=\"m\"><rect width=\"100\" height=\"100\" fill=\"#fff\"/></mask><rect x=\"2\" y=\"2\" width=\"16\" height=\"16\" fill=\"#00f\" mask=\"url(#m)\"/>",
    );
    assert_eq!((p(10, 17), p(2, 10), p(17, 10)), ([0, 0, 255, 255], [0, 0, 255, 255], [0, 0, 255, 255]));
    // 自分を指す mask の参照（輪）は使わない
    let p = c(
        "<mask id=\"m\"><rect width=\"100\" height=\"100\" fill=\"#fff\" mask=\"url(#m)\"/></mask><rect width=\"100\" height=\"100\" fill=\"#00f\" mask=\"url(#m)\"/>",
    );
    assert_eq!(p(50, 50), [0, 0, 255, 255]);
}

/// clip と mask のある文書で、範囲の描画が全体の切り出しと同じで、見積もり ≥ 実際（`fuzzing::render_ops` の確かめ）。
#[test]
fn effects_pass_render_checks() {
    let many = "<circle cx=\"30\" cy=\"30\" r=\"9\"/>".repeat(44);
    let docs = [
        "<clipPath id=\"c\"><circle cx=\"50\" cy=\"50\" r=\"30\"/><rect x=\"10\" y=\"10\" width=\"20\" height=\"70\"/></clipPath><g opacity=\".7\" clip-path=\"url(#c)\"><rect width=\"100\" height=\"100\" fill=\"#08f\"/><circle cx=\"70\" cy=\"40\" r=\"30\" fill=\"#f80\" style=\"mix-blend-mode:multiply\"/></g>".to_string(),
        format!("<clipPath id=\"c\" clipPathUnits=\"objectBoundingBox\">{many}<rect width=\".5\" height=\".5\" clip-path=\"url(#d)\"/></clipPath><clipPath id=\"d\"><circle cx=\"40\" cy=\"40\" r=\"35\"/></clipPath><rect x=\"5\" y=\"5\" width=\"90\" height=\"80\" fill=\"red\" stroke=\"#000\" stroke-width=\"6\" clip-path=\"url(#c)\"/>"),
        "<mask id=\"m\" maskContentUnits=\"objectBoundingBox\"><rect width=\"1\" height=\".6\" fill=\"#fff\" opacity=\".8\"/><g opacity=\".5\"><circle cx=\".5\" cy=\".5\" r=\".4\" fill=\"#888\"/><rect width=\".3\" height=\".9\" fill=\"#fff\" mask=\"url(#n)\"/></g></mask><mask id=\"n\" color-interpolation=\"linearRGB\"><rect width=\"100\" height=\"100\" fill=\"#ccc\"/></mask><g mask=\"url(#m)\" transform=\"rotate(10 50 50)\"><rect x=\"10\" y=\"10\" width=\"80\" height=\"80\" fill=\"#0a0\"/><circle cx=\"30\" cy=\"70\" r=\"20\" fill=\"#a00\"/></g>".to_string(),
        // mask の中の clip と入れ子の群（mask の層の矩形で切る。1 回目のレビュー）
        "<clipPath id=\"c\"><rect width=\"40\" height=\"100\"/></clipPath><mask id=\"m\" maskUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"100\" height=\"100\"><rect width=\"100\" height=\"100\" fill=\"white\" clip-path=\"url(#c)\"/><g opacity=\".8\"><g opacity=\".8\"><rect width=\"100\" height=\"100\" fill=\"#888\"/><rect width=\"30\" height=\"100\"/></g></g></mask><rect x=\"20\" y=\"20\" width=\"40\" height=\"40\" fill=\"blue\" mask=\"url(#m)\"/>".to_string(),
        // clip の被覆の層も開いた層の並びに積む（層の深さに数える。生成器が見つけた）
        "<clipPath id=\"gc\" clipPathUnits=\"objectBoundingBox\"><circle cx=\".5\" cy=\".5\" r=\".4\"/></clipPath><circle cx=\"24\" cy=\"57\" r=\"49\" id=\"i0\"/><use href=\"#i0\" x=\"3.4e38\" clip-path=\"url(#gc)\"/>".to_string(),
        "<clipPath id=\"c\"><use href=\"#r\"/></clipPath><mask id=\"m\" x=\"0\" y=\"0\" width=\"1\" height=\"1\"><rect width=\"100\" height=\"100\" fill=\"#fff\" clip-path=\"url(#c)\"/></mask><defs><rect id=\"r\" x=\"20\" y=\"20\" width=\"60\" height=\"40\"/></defs><use href=\"#g\" x=\"3\"/><g id=\"g\" mask=\"url(#m)\" clip-path=\"url(#c)\"><rect width=\"100\" height=\"100\" fill=\"#55f\"/></g>".to_string(),
        // 型紙の頭に別の型紙があっても、写しごとに中の型紙を飛ばす（2 回目のレビュー）
        format!(
            "<defs><g id=\"big\">{}</g></defs><mask id=\"a\"><mask id=\"b\"><mask id=\"c\"><rect width=\"9\" height=\"9\" fill=\"#fff\"/></mask><use href=\"#big\"/></mask><rect width=\"50\" height=\"50\" fill=\"#fff\" mask=\"url(#b)\"/></mask><rect width=\"9\" height=\"9\" mask=\"url(#c)\"/>{}",
            "<rect width=\"1\" height=\"1\" fill=\"#fff\"/>".repeat(60),
            "<rect width=\"40\" height=\"40\" fill=\"#0a0\" mask=\"url(#a)\"/>".repeat(60)
        ),
        // CSS の基本の形の clip-path：use で写す・mask の中・群の和・長い polygon と path・根（ADR-130）
        format!(
            "<defs><g id=\"s\" style=\"clip-path:circle(40%) fill-box\"><rect width=\"20\" height=\"20\" fill=\"#0a0\" stroke=\"#000\" stroke-width=\"3\"/></g></defs>{}<mask id=\"m\"><rect width=\"100\" height=\"100\" fill=\"#fff\" style=\"clip-path:inset(10% round 20%)\"/></mask><g mask=\"url(#m)\" style=\"clip-path:polygon(evenodd, {})\"><rect width=\"100\" height=\"100\" fill=\"#a0a\"/></g><path d=\"M0 0H50V50Z\" style=\"clip-path:path('{}') view-box\"/>",
            "<use href=\"#s\" x=\"7\" y=\"9\" transform=\"rotate(10)\"/>".repeat(30),
            "0 0, 100% 0, 50% 100%, ".repeat(40).trim_end_matches(", "),
            "M0 0L40 5L5 40Z".repeat(30)
        ),
        "<svg width=\"100\" height=\"100\" viewBox=\"0 0 50 50\" style=\"clip-path:ellipse(closest-side farthest-side at 30% 70%)\"><rect width=\"50\" height=\"50\" fill=\"#06f\"/></svg>".to_string(),
        // 据える clip：入れ子・子の層・mask の中・CSS の形と url の和・子ごとの型の中（ADR-131）
        format!(
            "<clipPath id=\"c\"><circle cx=\"40\" cy=\"40\" r=\"35\"/><rect x=\"50\" width=\"30\" height=\"90\"/></clipPath><clipPath id=\"e\">{}<rect width=\"60\" height=\"60\"/></clipPath><mask id=\"m\"><g clip-path=\"url(#c)\"><rect width=\"100\" height=\"100\" fill=\"#fff\"/><rect width=\"50\" height=\"50\" fill=\"#888\"/></g></mask><g clip-path=\"url(#c)\"><g style=\"clip-path:circle(45%)\"><rect width=\"90\" height=\"90\" fill=\"#06f\" stroke=\"#f00\" stroke-width=\"8\"/><g opacity=\".6\"><circle cx=\"30\" cy=\"60\" r=\"30\" fill=\"#0a0\"/></g><g clip-path=\"url(#e)\"><rect width=\"100\" height=\"100\" fill=\"#a0a\"/></g></g><rect y=\"60\" width=\"100\" height=\"40\" fill=\"#880\" mask=\"url(#m)\"/></g>",
            "<rect x=\"200\" width=\"1\" height=\"1\"/>".repeat(43)
        ),
        // 引けない効果の隔て・子ごとの型の鎖・影の木の文脈の CSS の clip-path（2 回目のレビュー）
        format!(
            "<style>g > rect {{ clip-path: url(#c) }}</style><clipPath id=\"big\"><rect width=\"100\" height=\"100\"/>{}</clipPath><clipPath id=\"c\" clip-path=\"url(#big)\"><rect width=\"50.5\" height=\"100\"/><use href=\"#r\"/></clipPath><g opacity=\".6\"><rect id=\"r\" x=\"50.5\" width=\"40\" height=\"90\" fill=\"#f0f\"/></g><use href=\"#r\" y=\"5\"/><g clip-path=\"url(#nothere)\"><rect width=\"30\" height=\"30\" fill=\"#0ff\" style=\"mix-blend-mode:screen\"/></g>",
            "<rect x=\"200\" width=\"1\" height=\"1\"/>".repeat(43)
        ),
    ];
    let mut reached = 0;
    for doc in &docs {
        for head in
            [[0u8, 0, 0, 0], [8, 0, 0, 0], [8, 128, 128, 0x33], [8, 255, 255, 0xff], [2, 9, 9, 9], [1, 40, 80, 0x77]]
        {
            let mut data = head.to_vec();
            data.extend_from_slice(svg(doc).as_bytes());
            let out = crate::fuzzing::render_ops(&data);
            assert_eq!(out.check, crate::fuzzing::Check::Ok, "{} {head:?}", doc.get(..120).unwrap_or(doc));
            reached += usize::from(out.reached);
        }
    }
    assert!(reached >= 20, "{reached}");
}

/// C2a の 1 回目のレビューの形（Chrome の値。ADR-124）。
#[test]
fn clip_mask_review_cases() {
    let c = |body: &str| pixel_at(&svg(body));
    let white = "<rect width=\"100\" height=\"100\" fill=\"#fff\"/>";
    // mask の中の clip の層は mask の層の矩形で切る（要素より広い mask の中身）
    let p = c(
        "<clipPath id=\"c\"><rect width=\"40\" height=\"100\"/></clipPath><mask id=\"m\" maskUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"100\" height=\"100\"><rect width=\"100\" height=\"100\" fill=\"white\" clip-path=\"url(#c)\"/></mask><rect x=\"20\" y=\"20\" width=\"40\" height=\"40\" fill=\"blue\" mask=\"url(#m)\"/>",
    );
    assert_eq!((p(45, 30), p(30, 30)), ([0, 0, 0, 0], [0, 0, 255, 255]));
    // 根の群の最初の節が型紙の節でも、根の群を開いてから型紙を飛ばす（2 回目の直しの後戻り）
    let p = pixel_at(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"100\" height=\"100\" clip-path=\"url(#c)\"><clipPath id=\"c\"><rect width=\"50\" height=\"100\"/></clipPath><rect width=\"100\" height=\"100\" fill=\"#0f0\"/></svg>",
    );
    assert_eq!((p(25, 50), p(75, 50)), ([0, 255, 0, 255], [0, 0, 0, 0]));
    // 群の範囲に入った型紙の節は群の節に数えない（畳まない・消さない）
    let p = c(
        "<g opacity=\"0.5\"><mask id=\"m\"><rect width=\"100\" height=\"100\" fill=\"white\"/></mask></g><rect width=\"100\" height=\"100\" fill=\"blue\" mask=\"url(#m)\"/>",
    );
    assert_eq!(p(50, 50), [0, 0, 255, 255]);
    let p = c(&format!(
        "{white}<g opacity=\"0.5\"><clipPath id=\"c\"><rect width=\"50\" height=\"100\"/></clipPath><rect width=\"100\" height=\"100\"/></g><rect y=\"80\" width=\"100\" height=\"20\" fill=\"blue\" clip-path=\"url(#c)\"/>"
    ));
    assert_eq!(p(25, 40)[0], 127);
    // 型紙の根の clip-path は外接矩形の要る数に数えない（あとの兄弟の箱が足される）
    let p = c(
        "<clipPath id=\"a\"><rect width=\"100\" height=\"100\"/></clipPath><mask id=\"o\"><rect width=\"100\" height=\"100\" fill=\"white\"/></mask><g mask=\"url(#o)\"><rect x=\"10\" y=\"10\" width=\"20\" height=\"20\" fill=\"blue\"/><clipPath id=\"c\" clip-path=\"url(#a)\"><rect width=\"5\" height=\"5\"/></clipPath><rect x=\"60\" y=\"60\" width=\"30\" height=\"30\" fill=\"#0f0\"/></g><rect x=\"0\" y=\"90\" width=\"5\" height=\"5\" clip-path=\"url(#c)\"/>",
    );
    assert_eq!(p(75, 75), [0, 255, 0, 255]);
    // clipPath の子の use とその参照先の両方の clip-path を掛ける
    let p = c(
        "<clipPath id=\"a\"><rect width=\"100\" height=\"50\"/></clipPath><clipPath id=\"b\"><rect width=\"50\" height=\"100\"/></clipPath><defs><rect id=\"r\" width=\"100\" height=\"100\" clip-path=\"url(#b)\"/></defs><clipPath id=\"c\"><use href=\"#r\" clip-path=\"url(#a)\"/></clipPath><rect width=\"100\" height=\"100\" fill=\"red\" clip-path=\"url(#c)\"/>",
    );
    assert_eq!((p(25, 25), p(25, 75), p(75, 25)), ([255, 0, 0, 255], [0, 0, 0, 0], [0, 0, 0, 0]));
    // 入れ子の svg の clip-path は x・y と viewBox のあとの座標系で掛ける
    let p = c(
        "<clipPath id=\"c\"><rect width=\"30\" height=\"30\"/></clipPath><svg x=\"20\" y=\"20\" width=\"60\" height=\"60\" viewBox=\"0 0 30 30\" clip-path=\"url(#c)\" overflow=\"visible\"><rect x=\"-20\" y=\"-20\" width=\"100\" height=\"100\" fill=\"blue\"/></svg>",
    );
    assert_eq!((p(50, 50), p(10, 10), p(85, 50)), ([0, 0, 255, 255], [0, 0, 0, 0], [0, 0, 0, 0]));
    // mask の領域の縁が画素の中心に乗るとき：左と上は外、右と下は内
    let p = c(
        "<mask id=\"m\" maskUnits=\"userSpaceOnUse\" x=\"20.5\" y=\"20.5\" width=\"40\" height=\"40\"><rect width=\"100\" height=\"100\" fill=\"white\"/></mask><rect width=\"100\" height=\"100\" fill=\"blue\" mask=\"url(#m)\"/>",
    );
    assert_eq!((p(20, 40)[3], p(21, 40)[3], p(60, 40)[3], p(61, 40)[3]), (0, 255, 255, 0));
    // 和の型の clip と不透明度は α に畳む（127）。mask や子 43 の clip とは畳まない（126）
    let op = |fx: &str, defs: &str| {
        c(&format!("{white}{defs}<rect width=\"100\" height=\"100\" opacity=\".5\" {fx}/>"))(30, 30)[0]
    };
    let clip = "<clipPath id=\"c\"><rect width=\"60\" height=\"60\"/></clipPath>";
    assert_eq!(op("clip-path=\"url(#c)\"", clip), 127);
    let mask = "<mask id=\"m\"><rect width=\"100\" height=\"100\" fill=\"#fff\"/></mask>";
    assert_eq!(op("mask=\"url(#m)\"", mask), 126);
    let many = format!(
        "<clipPath id=\"c\"><rect width=\"60\" height=\"60\"/>{}</clipPath>",
        "<rect x=\"200\" width=\"1\" height=\"1\"/>".repeat(42)
    );
    assert_eq!(op("clip-path=\"url(#c)\"", &many), 126);
    // 42 の境は描く子の要素で数える（形が空の rect・line も数える）
    let seam = "<rect width=\"50.5\" height=\"100\"/><rect x=\"50.5\" width=\"49.5\" height=\"100\"/>";
    let small = "<rect x=\"200\" width=\"1\" height=\"1\"/>".repeat(40);
    for extra in ["<rect width=\"0\" height=\"5\"/>", "<line x2=\"5\"/>"] {
        let p = c(&format!(
            "<clipPath id=\"c\">{seam}{small}{extra}</clipPath><rect width=\"100\" height=\"100\" fill=\"#00f\" clip-path=\"url(#c)\"/>"
        ));
        assert_eq!(p(50, 50)[3], 192, "{extra}");
    }
}

/// C2a の 2 回目のレビューの形（Chrome の値。ADR-125）。
#[test]
fn clip_mask_review2_cases() {
    let c = |body: &str| pixel_at(&svg(body));
    let white = r##"<rect width="100" height="100" fill="#fff"/>"##;
    let seam = r##"<rect width="50.5" height="100"/><rect x="50.5" width="49.5" height="100"/>"##;
    let dots = r##"<rect x="200" width="1" height="1"/>"##.repeat(40);
    let blue = r##"<rect width="100" height="100" fill="#00f" clip-path="url(#c)"/>"##;
    // 子ごとの型：自身の clip-path が引けない・子の clip-path が引けない・子の形が空でも clip-path がある・use は参照先の
    // visibility で数える（継ぎ目が α 192）。和の型：use の参照先が hidden なら数えない（255）
    for (body, a) in [
        (format!(r##"<clipPath id="c" clip-path="url(#nothere)">{seam}</clipPath>{blue}"##), 192),
        (
            format!(
                r##"<clipPath id="c"><rect width="50.5" height="100"/><rect x="50.5" width="49.5" height="100" clip-path="url(#nothere)"/></clipPath>{blue}"##
            ),
            192,
        ),
        (
            format!(
                r##"<clipPath id="big"><rect width="100" height="100"/></clipPath><clipPath id="c">{seam}<rect width="0" height="5" clip-path="url(#big)"/></clipPath>{blue}"##
            ),
            192,
        ),
        (
            format!(
                r##"<defs><rect id="v" x="200" width="1" height="1" visibility="visible"/></defs><clipPath id="c">{seam}{dots}<use href="#v" visibility="hidden"/></clipPath>{blue}"##
            ),
            192,
        ),
        (
            format!(
                r##"<defs><rect id="h" x="200" width="1" height="1" visibility="hidden"/></defs><clipPath id="c">{seam}{dots}<use href="#h"/></clipPath>{blue}"##
            ),
            255,
        ),
        // use 自身の clip-path も、参照先の clip-path も子ごと
        (
            format!(
                r##"<clipPath id="big"><rect width="100" height="100"/></clipPath><defs><rect id="t" x="50.5" width="49.5" height="100"/></defs><clipPath id="c"><rect width="50.5" height="100"/><use href="#t" clip-path="url(#big)"/></clipPath>{blue}"##
            ),
            192,
        ),
        // 隠れた子の clip-path は数えない
        (
            format!(
                r##"<clipPath id="big"><rect width="100" height="100"/></clipPath><clipPath id="c">{seam}<rect width="1" height="1" visibility="hidden" clip-path="url(#big)"/></clipPath>{blue}"##
            ),
            255,
        ),
    ] {
        let p = c(&body);
        assert_eq!(p(50, 50), [0, 0, a, a], "{}", body.get(..160).unwrap_or(&body));
        assert_eq!(p(20, 50), [0, 0, 255, 255]);
    }
    // 自身の clip-path の鎖の先が子ごと（子 43 の clipPath）なら子ごと。不透明度は α に畳まない（Chrome は 126）
    let big = format!(
        r##"<clipPath id="big"><rect width="100" height="100"/>{dots}<rect x="200" width="1" height="1"/><rect x="200" width="1" height="1"/></clipPath>"##
    );
    let p = c(&format!(r##"{white}{big}<clipPath id="c" clip-path="url(#big)">{seam}</clipPath>{blue}"##));
    assert_eq!(p(50, 50), [63, 63, 255, 255]);
    let p = c(&format!(
        r##"{white}{big}<clipPath id="d" clip-path="url(#big)"><rect width="100" height="100"/></clipPath><clipPath id="c" clip-path="url(#d)">{seam}</clipPath>{blue}"##
    ));
    assert_eq!(p(50, 50), [63, 63, 255, 255]);
    let p = c(&format!(
        r##"{white}{big}<clipPath id="c" clip-path="url(#big)"><rect width="100" height="100"/></clipPath><rect width="100" height="100" fill="#000" opacity=".5" clip-path="url(#c)"/>"##
    ));
    assert_eq!((p(50, 50), p(20, 50)), ([126, 126, 126, 255], [126, 126, 126, 255]));
    // 和の型の clip は shape-rendering を見ない（crispEdges でも反エイリアス。子ごとの型は crispEdges を使う）
    let circle = r##"<clipPath id="c"><circle cx="50" cy="50" r="30.3"/></clipPath>"##;
    let crisp = pixel_at(&format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100" shape-rendering="crispEdges">{white}{circle}{blue}</svg>"##
    ));
    let smooth = c(&format!("{white}{circle}{blue}"));
    assert!((0..100).all(|x| crisp(x, 50) == smooth(x, 50)));
    assert_ne!(crisp(19, 50), [255, 255, 255, 255]);
    // 影の木の文脈の CSS の clip-path は、その文脈の実体にだけ掛ける
    let p = c(&format!(
        r##"<style>rect:only-child {{ clip-path: url(#c) }}</style>{white}<clipPath id="c"><path d="M0 0H50V100H0Z"/></clipPath><g><rect id="r" width="100" height="50" fill="#00f"/><circle r="1" cx="-5"/></g><use href="#r" y="50"/>"##
    ));
    assert_eq!((p(70, 10), p(70, 90), p(30, 90)), ([0, 0, 255, 255], [255, 255, 255, 255], [0, 0, 255, 255]));
    let p = c(&format!(
        r##"<style>g > rect {{ clip-path: url(#c) }}</style>{white}<clipPath id="c"><path d="M0 0H50V100H0Z"/></clipPath><g><rect id="r" width="100" height="50" fill="#00f"/></g><use href="#r" y="50"/>"##
    ));
    assert_eq!((p(70, 10), p(70, 90)), ([255, 255, 255, 255], [0, 0, 255, 255]));
    // 引けない clip-path・mask の群も隔てる（中の混ぜ方は群の中だけ）。外の不透明度は α に畳む
    let mix = r##"<rect width="50" height="50" fill="#f80"/><rect x="25" y="25" width="50" height="50" fill="#08f" style="mix-blend-mode:multiply"/>"##;
    let gray = r##"<rect width="100" height="100" fill="#888"/>"##;
    for fx in [
        r##"<clipPath id="c" display="none"><rect width="100" height="100"/></clipPath><g clip-path="url(#c)">"##,
        r##"<g mask="url(#nothere)">"##,
        r##"<g clip-path="url(#nothere)">"##,
        r##"<mask id="c"><rect width="100" height="100" fill="#fff"/></mask><g clip-path="url(#c)">"##,
    ] {
        let p = c(&format!("{gray}{fx}{mix}</g>"));
        assert_eq!((p(50, 50), p(30, 30)), ([0, 136, 255, 255], [0, 73, 0, 255]), "{fx}");
    }
    let fold = c(&format!(
        r##"{white}<g opacity=".5"><circle cx="50" cy="50" r="30.3" fill="#00f" clip-path="url(#nothere)"/></g>"##
    ));
    let fill = c(&format!(r##"{white}<circle cx="50" cy="50" r="30.3" fill="#00f" fill-opacity=".5"/>"##));
    assert!((0..100).all(|x| fold(x, 50) == fill(x, 50)));
    // display: contents の clipPath・mask は参照がないのと同じ
    for d in [
        r##"<clipPath id="c" style="display: contents"><rect width="50" height="100"/></clipPath><rect width="100" height="100" fill="#00f" clip-path="url(#c)"/>"##,
        r##"<mask id="m" style="display: contents"><rect width="50" height="100" fill="#fff"/></mask><rect width="100" height="100" fill="#00f" mask="url(#m)"/>"##,
    ] {
        assert_eq!(c(&format!("{white}{d}"))(90, 50), [0, 0, 255, 255]);
    }
    // linearRGB の mask は、中身の要素ごとに色を直してから重ねる（輝度は直さない）
    let p = c(&format!(
        r##"{white}<mask id="m" color-interpolation="linearRGB"><rect width="100" height="100" fill="#3a7" fill-opacity=".6"/><rect x="20" y="20" width="40" height="40" fill="#fff" fill-opacity=".5"/></mask><g mask="url(#m)"><rect x="5" y="5" width="90" height="90" fill="#03c"/></g>"##
    ));
    assert_eq!((p(10, 10), p(40, 40)), ([208, 217, 246, 255], [103, 133, 225, 255]));
    // 子の sRGB は直さない・mask が sRGB でも子の linearRGB は直す
    let m = |mask: &str, child: &str| {
        c(&format!(
            r##"{white}<mask id="m" color-interpolation="{mask}"><rect width="100" height="100" fill="#3a7" color-interpolation="{child}"/></mask><rect width="100" height="100" fill="#000" mask="url(#m)"/>"##
        ))(50, 50)
    };
    assert_eq!((m("linearRGB", "sRGB"), m("sRGB", "linearRGB")), ([114, 114, 114, 255], [176, 176, 176, 255]));
}

/// C2a の 3 回目のレビューの形（Chrome の値。ADR-126）。
#[test]
fn clip_mask_review3_cases() {
    let c = |body: &str| pixel_at(&svg(body));
    let white = r##"<rect width="100" height="100" fill="#fff"/>"##;
    let blue = r##"<rect width="100" height="100" fill="#00f" clip-path="url(#c)"/>"##;
    let seam = r##"<rect width="50.5" height="100"/><rect x="50.5" width="49.5" height="100"/>"##;
    let clip30 = r##"<clipPath id="c"><rect width="30" height="100"/></clipPath>"##;
    // display: none の g の中の clipPath・mask は使う（中の入れ物も）。defs・入れ子の svg の display: none は使わない
    for (wrap, cut) in [
        (format!(r##"<g display="none">{clip30}</g>"##), true),
        (format!(r##"<g style="display:none"><defs>{clip30}</defs></g>"##), true),
        (format!(r##"<g display="none"><switch><g>{clip30}</g></switch></g>"##), true),
        (format!(r##"<defs display="none">{clip30}</defs>"##), false),
        (format!(r##"<svg display="none">{clip30}</svg>"##), false),
    ] {
        let p = c(&format!("{white}{wrap}{blue}"));
        let want = if cut { [255, 255, 255, 255] } else { [0, 0, 255, 255] };
        assert_eq!((p(40, 50), p(20, 50)), (want, [0, 0, 255, 255]), "{wrap}");
    }
    let p = c(&format!(
        r##"{white}<g display="none"><mask id="m"><rect width="30" height="100" fill="#fff"/></mask></g><rect width="100" height="100" fill="#00f" mask="url(#m)"/>"##
    ));
    assert_eq!(p(40, 50), [255, 255, 255, 255]);
    // 自身の clip-path の行き先が display: none の g の中でも引ける（和の型のまま）
    let p = c(&format!(
        r##"{white}<g display="none"><clipPath id="d"><rect width="100" height="100"/></clipPath></g><clipPath id="c" clip-path="url(#d)">{seam}</clipPath>{blue}"##
    ));
    assert_eq!(p(50, 50), [0, 0, 255, 255]);
    // 鎖の途中が引けない・自身の clip-path が mask を指すなら子ごと
    for own in [
        r##"<clipPath id="d" clip-path="url(#nothere)"><rect width="100" height="100"/></clipPath><clipPath id="c" clip-path="url(#d)">"##,
        r##"<mask id="m"><rect width="100" height="100" fill="#fff"/></mask><clipPath id="c" clip-path="url(#m)">"##,
    ] {
        assert_eq!(c(&format!("{white}{own}{seam}</clipPath>{blue}"))(50, 50), [63, 63, 255, 255], "{own}");
    }
    // 根の svg の clip-path は根の CSS の箱の座標系（viewBox の前）と箱
    let p = pixel_at(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100" viewBox="10 10 50 50" clip-path="url(#c)"><clipPath id="c"><rect x="10" y="10" width="25" height="50"/></clipPath><rect width="100" height="100" fill="#00f"/></svg>"##,
    );
    assert_eq!((p(40, 50), p(30, 30)), ([0, 0, 0, 0], [0, 0, 255, 255]));
    let p = pixel_at(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100" clip-path="url(#c)"><clipPath id="c" clipPathUnits="objectBoundingBox"><rect width=".5" height="1"/></clipPath><rect x="60" y="10" width="20" height="30" fill="#00f"/><rect x="10" y="10" width="20" height="30" fill="#00f"/></svg>"##,
    );
    assert_eq!((p(65, 20), p(20, 20)), ([0, 0, 0, 0], [0, 0, 255, 255]));
    // clipPath の中の display: contents の use は使わず、数えない
    let p = c(&format!(
        r##"{white}<defs><rect id="r" width="30" height="100"/></defs><clipPath id="c"><use href="#r" style="display:contents"/></clipPath>{blue}"##
    ));
    assert_eq!(p(20, 50), [255, 255, 255, 255]);
    let p = c(&format!(
        r##"{white}<defs><rect id="r" x="200" width="1" height="1"/></defs><clipPath id="big"><rect width="100" height="100"/></clipPath><clipPath id="c">{seam}<use href="#r" style="display:contents" clip-path="url(#big)"/></clipPath>{blue}"##
    ));
    assert_eq!(p(50, 50), [0, 0, 255, 255]);
    // 変形が逆にできない子も 42 の境に数える
    let dots = r##"<rect x="200" width="1" height="1"/>"##.repeat(40);
    for t in ["scale(0)", "matrix(1 2 2 4 0 0)"] {
        let p = c(&format!(
            r##"{white}<clipPath id="c">{seam}{dots}<rect width="1" height="1" transform="{t}"/></clipPath>{blue}"##
        ));
        assert_eq!(p(50, 50), [63, 63, 255, 255], "{t}");
    }
    // 移動だけの部分パスの点も objectBoundingBox に入る
    let p = c(&format!(
        r##"{white}<clipPath id="c" clipPathUnits="objectBoundingBox"><rect width=".5" height="1"/></clipPath><g clip-path="url(#c)"><rect x="10" y="10" width="30" height="30" fill="#00f"/><path d="M90 90"/></g>"##
    ));
    assert_eq!(p(30, 20), [0, 0, 255, 255]);
}

/// C2a の 4 回目のレビューの形（Chrome の値。ADR-127。foreignObject の中は ADR-129 の sumie の形）。
#[test]
fn clip_mask_review4_cases() {
    let c = |body: &str| pixel_at(&svg(body));
    let white = r##"<rect width="100" height="100" fill="#fff"/>"##;
    let blue = r##"<rect width="100" height="100" fill="#00f" clip-path="url(#c)"/>"##;
    let clip30 = r##"<clipPath id="c"><rect width="30" height="100"/></clipPath>"##;
    // objectBoundingBox の箱：続く移動は最後の 1 つ。末尾の移動は、描く区間がないか曲線があれば入れる
    let obb = r##"<clipPath id="c" clipPathUnits="objectBoundingBox"><rect width=".5" height="1"/></clipPath>"##;
    let edge = |d: &str| {
        let p = c(&format!(
            r##"{white}{obb}<g clip-path="url(#c)"><rect x="10" y="10" width="30" height="30" fill="#00f"/><path d="{d}"/></g>"##
        ));
        (10..41).find(|&x| p(x, 20) == [255, 255, 255, 255]).unwrap_or(41)
    };
    for (d, want) in [
        ("M60 20 M20 20 L21 21", 25),
        ("M60 20 M20 20 Q20 21 21 21", 25),
        ("M10 10 Q25 10 40 40 M60 20 M50 20", 30),
        ("M60 20 M50 20", 30),
        ("M50 20 M60 20", 35),
        ("M10 10 Q25 10 40 40 M60 20", 35),
        ("M10 10 A5 5 0 0 1 20 20 M60 20", 35),
        ("M10 10 L40 40 M60 20", 25),
        ("M20 20 L21 21 Z M60 20", 25),
        ("M90 90", 40),
    ] {
        assert_eq!(edge(d), want, "{d}");
    }
    // 入れ物でない要素の子の clipPath は使わない（display: none の g の中でも、外でも）
    for wrap in [
        format!(r##"<g display="none"><rect width="1" height="1">{clip30}</rect></g>"##),
        format!(r##"<g display="none"><use href="#x">{clip30}</use></g>"##),
        format!(r##"<g display="none"><linearGradient>{clip30}</linearGradient></g>"##),
        format!(r##"<g display="none"><title>{clip30}</title></g>"##),
        format!(r##"<rect width="1" height="1" fill="none">{clip30}</rect>"##),
        format!(r##"<defs><linearGradient>{clip30}</linearGradient></defs>"##),
    ] {
        assert_eq!(c(&format!("{white}{wrap}{blue}"))(40, 50), [0, 0, 255, 255], "{wrap}");
    }
    // foreignObject の中の clipPath・mask は使わない（foreignObject は対象外。Chrome は直下の svg の中を使うが既知の差。
    // ユーザーの判断。ADR-129）
    for wrap in [
        format!(r##"<foreignObject width="10" height="10"><svg>{clip30}</svg></foreignObject>"##),
        format!(r##"<a><foreignObject><svg><defs>{clip30}</defs></svg></foreignObject></a>"##),
        format!(r##"<foreignObject>{clip30}</foreignObject>"##),
        format!(r##"<defs><foreignObject><svg>{clip30}</svg></foreignObject></defs>"##),
        format!(r##"<g display="none"><foreignObject><svg>{clip30}</svg></foreignObject></g>"##),
        format!(r##"<switch><foreignObject><svg>{clip30}</svg></foreignObject><g/></switch>"##),
    ] {
        assert_eq!(c(&format!("{white}{wrap}{blue}"))(40, 50), [0, 0, 255, 255], "{wrap}");
    }
    let p = c(&format!(
        r##"{white}<foreignObject><svg><mask id="m"><rect width="30" height="100" fill="#fff"/></mask></svg></foreignObject><rect width="100" height="100" fill="#00f" mask="url(#m)"/>"##
    ));
    assert_eq!(p(40, 50), [0, 0, 255, 255]);
    // 入れ物の中は使う
    for wrap in [
        format!(r##"<g display="none"><symbol>{clip30}</symbol></g>"##),
        format!(r##"<g display="none"><a>{clip30}</a></g>"##),
        format!(r##"<defs><pattern>{clip30}</pattern></defs>"##),
        format!(r##"<defs><marker>{clip30}</marker></defs>"##),
    ] {
        assert_eq!(c(&format!("{white}{wrap}{blue}"))(40, 50), [255, 255, 255, 255], "{wrap}");
    }
}

/// CSS の基本の形の clip-path（Chrome の値：scratchpad の c2b-probe の照らしで全画素が同じ形の、縁から離れた点。ADR-130）。
#[test]
fn clip_shapes_follow_chrome() {
    let c = |body: &str| pixel_at(&svg(body));
    let white = r##"<rect width="100" height="100" fill="white"/>"##;
    let r = |clip: &str| {
        format!(
            r##"{white}<rect x="20" y="20" width="60" height="40" fill="#008000" stroke="#008000" stroke-width="10" style="clip-path:{clip}"/>"##
        )
    };
    let green = [0, 128, 0, 255];
    let w = [255, 255, 255, 255];
    // 箱：既定・border-box・margin-box は線の箱（15〜85）、fill-box・padding-box・content-box は塗りの箱（20〜80）、view-box は
    // 表示の領域（切らない）
    for (clip, inner) in [
        ("inset(0)", false),
        ("inset(0) border-box", false),
        ("inset(0) margin-box", false),
        ("stroke-box", false),
        ("view-box", false),
        ("fill-box", true),
        ("inset(0) padding-box", true),
        ("inset(0) content-box", true),
        ("fill-box inset(0)", true),
    ] {
        let p = c(&r(clip));
        assert_eq!((p(17, 40), p(50, 17)), if inner { (w, w) } else { (green, green) }, "{clip}");
        assert_eq!(p(50, 40), green, "{clip}");
    }
    // circle()：既定は closest-side（線の箱 70×50 で半径 25）、% は √(w²+h²)/√2 に対して
    let p = c(&r("circle()"));
    assert_eq!((p(50, 40), p(50, 17), p(22, 40)), (green, green, w));
    let p = c(&r("circle(farthest-side)"));
    assert_eq!((p(17, 40), p(50, 17)), (green, green));
    // ellipse(20px 10px at left top)：中心は箱の左上（15, 15）
    let p = c(&r("ellipse(20px 10px at left top)"));
    assert_eq!((p(20, 18), p(40, 30), p(50, 40)), (green, w, w));
    // rect(t r b l)：辺の位置（右・下も左・上から）、auto は 0・100%
    let p = c(&r("rect(5px 50px 30px 10px)"));
    assert_eq!((p(30, 30), p(70, 30), p(30, 50)), (green, w, w));
    let p = c(&r("rect(auto auto 30px auto)"));
    assert_eq!((p(17, 30), p(17, 50)), (green, w));
    // xywh・polygon（% は箱）・path（原点は箱の左上。偶奇）
    let p = c(&r("xywh(0 0 50% 50%)"));
    assert_eq!((p(30, 30), p(60, 30), p(30, 50)), (green, w, w));
    let p = c(&r("polygon(evenodd, 0 0, 100% 0, 100% 100%, 0 100%, 0 0, 50% 0, 50% 100%, 0 100%)"));
    assert_eq!((p(30, 40), p(70, 40)), (w, green));
    let p = c(&r("path(evenodd, 'M0 0H60V40H0zM10 10H30V30H10z')"));
    assert_eq!((p(20, 20), p(35, 35), p(80, 40)), (green, w, w));
    // inset の round の % は参照の箱の幅・高さ（inset(0 0 50% 0 round 25%) は半径 25 の角）
    let p = pixel_at(&svg(&format!(
        r##"{white}<rect width="100" height="100" fill="#00f" style="clip-path:inset(0 0 50% 0 round 25%)"/>"##
    )));
    assert_eq!((p(2, 2), p(10, 10), p(50, 25), p(50, 60)), (w, [0, 0, 255, 255], [0, 0, 255, 255], w));
    // 要素の変形のあとの座標系・g は子の箱の和・use は x・y のあと
    let p = c(&format!(
        r##"{white}<rect x="10" y="10" width="40" height="40" fill="#008000" transform="scale(2)" style="clip-path:inset(0 50% 0 0) fill-box"/>"##
    ));
    assert_eq!((p(30, 50), p(70, 50)), (green, w));
    let p = c(&format!(
        r##"{white}<g style="clip-path:inset(0) fill-box"><rect x="10" y="10" width="40" height="40" fill="#008000"/><rect x="60" y="60" width="30" height="30" fill="#008000" stroke="#008000" stroke-width="10"/></g>"##
    ));
    assert_eq!((p(88, 75), p(93, 75)), (green, w));
    let p = c(&format!(
        r##"{white}<defs><rect id="u" x="20" y="20" width="60" height="40" fill="#008000"/></defs><use href="#u" x="5" style="clip-path:inset(0 50% 0 0)"/>"##
    ));
    assert_eq!((p(40, 40), p(60, 40)), (green, w));
    // 線の箱は破線を見ず、線がなければ塗りの箱（stroke-opacity 0 の線は入れる）
    let line = |extra: &str, clip: &str| {
        c(&format!(
            r##"{white}<line x1="10" y1="50" x2="90" y2="50" stroke="#008000" stroke-width="20" {extra} style="clip-path:{clip} stroke-box"/>"##
        ))
    };
    // 線の箱 0〜100（square の端。破線を見ない）の 25% から
    for extra in [r##"stroke-linecap="square""##, r##"stroke-linecap="square" stroke-dasharray="1 1""##] {
        let p = line(extra, "inset(0 0 0 25%)");
        assert_eq!((p(20, 50), p(30, 50)), (w, green), "{extra}");
    }
    let p = c(&format!(
        r##"{white}<rect x="20" y="20" width="60" height="60" fill="#008000" stroke="none" stroke-width="20" style="clip-path:inset(0 0 0 75%) stroke-box"/>"##
    ));
    assert_eq!((p(60, 50), p(70, 50)), (w, green));
    // 根の svg の形は根の CSS の箱
    let p = pixel_at(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100" viewBox="0 0 50 50" style="clip-path:inset(0 50% 0 0)"><rect width="50" height="50" fill="#00f"/></svg>"##,
    );
    assert_eq!((p(40, 50), p(60, 50)), ([0, 0, 255, 255], [0, 0, 0, 0]));
    // 不透明度は α に畳む（和の型）
    let p = c(&format!(
        r##"{white}<rect width="100" height="100" fill="#000" opacity=".5" style="clip-path:inset(10px)"/>"##
    ));
    assert_eq!((p(50, 50), p(5, 5)), ([127, 127, 127, 255], w));
}

/// 層の要らない群の和の型の clip は描くたびに掛ける（Chrome の値：scratchpad の c2c。ADR-131）。
#[test]
fn clips_apply_per_draw() {
    let c = |body: &str| pixel_at(&svg(body));
    let white = r##"<rect width="100" height="100" fill="#fff"/>"##;
    let clip = r##"<clipPath id="c"><rect width="50.5" height="100"/></clipPath>"##;
    let two = r##"<rect width="80" height="100" fill="#000"/><rect x="20" width="80" height="100" fill="#000"/>"##;
    let gray = |v: u8| [v, v, v, 255];
    // 重なる 2 つの描画：継ぎ目の画素は 1 − (1 − 0.5)² = 0.75（隔てだけの群・CSS の形も）
    for g in [r##"<g clip-path="url(#c)">"##, r##"<g clip-path="url(#c)" style="isolation:isolate">"##] {
        assert_eq!(c(&format!("{white}{clip}{g}{two}</g>"))(50, 50), gray(63), "{g}");
    }
    assert_eq!(
        c(&format!(r##"{white}<g style="clip-path:inset(0 49.5px 0 0) view-box">{two}</g>"##))(50, 50),
        gray(63)
    );
    // 入れ子：被覆の積（直交する縁）
    let p = c(&format!(
        r##"{white}{clip}<clipPath id="c2"><rect width="100" height="50.5"/></clipPath><g clip-path="url(#c)"><g clip-path="url(#c2)">{two}</g></g>"##
    ));
    assert_eq!((p(50, 50), p(30, 50)), (gray(143), gray(63)));
    // 群に層があれば層に描いてから掛ける（不透明度：0.5 × 0.5）。子の層の合成には 1 度だけ
    assert_eq!(c(&format!(r##"{white}{clip}<g clip-path="url(#c)" opacity=".5">{two}</g>"##))(50, 50), gray(191));
    let p = c(&format!(
        r##"{white}{clip}<g clip-path="url(#c)"><g opacity=".5"><rect width="100" height="100" fill="#000"/><rect x="200" width="1" height="1"/></g></g>"##
    ));
    assert_eq!((p(50, 50), p(30, 50)), (gray(191), gray(127)));
    // 子ごとの型の clip は今のまま（層に描いてから掛ける）
    let each = format!(
        r##"<clipPath id="c"><rect width="50.5" height="100"/>{}</clipPath>"##,
        r##"<rect x="200" width="1" height="1"/>"##.repeat(43)
    );
    assert_eq!(c(&format!(r##"{white}{each}<g clip-path="url(#c)">{two}</g>"##))(50, 50), gray(127));
    // 部分木に混ぜ方のある clip の群は隔てて層に描く（Chrome 126・sumie 127：前からの ±1）
    let p = c(&format!(
        r##"{white}{clip}<g clip-path="url(#c)"><rect width="100" height="100" fill="#888"/><rect width="100" height="100" fill="#f00" style="mix-blend-mode:multiply"/></g>"##
    ));
    assert_eq!(p(50, 50)[..1], [195]);
    assert!(p(50, 50)[1] >= 126);
}

/// C2b-A・C2c の 1 回目のレビューの形（Chrome の値。ADR-132）。
#[test]
fn clip_shapes_review1_cases() {
    let c = |body: &str| pixel_at(&svg(body));
    let white = r##"<rect width="100" height="100" fill="#fff"/>"##;
    let green = [0, 128, 0, 255];
    let w = [255, 255, 255, 255];
    // 入れ物の線の箱に面積 0 の子（線のない横線・移動だけの path・use・入れ子の g）は入れない
    for child in [
        r##"<line x1="0" y1="5" x2="100" y2="5"/>"##,
        r##"<g><line x1="0" y1="5" x2="100" y2="5"/></g>"##,
        r##"<path d="M0 5" stroke="#000" stroke-width="2"/>"##,
    ] {
        let p = c(&format!(
            r##"{white}<g style="clip-path: inset(0 0 0 50%)">{child}<rect x="50" y="10" width="40" height="80" fill="#008000"/></g>"##
        ));
        assert_eq!((p(60, 50), p(80, 50)), (w, green), "{child}");
    }
    // clip-path: inherit の em は親（宣言した要素）の文字の大きさで解く
    let p = c(&format!(
        r##"{white}<g style="font-size:10px; clip-path: circle(2em)"><rect width="100" height="100" fill="none"/><rect x="30" y="30" width="40" height="40" fill="#008000" style="font-size:2px; clip-path: inherit"/></g>"##
    ));
    assert_eq!((p(50, 35), p(35, 50)), (green, green));
    // 折り返す round の角も線の箱（右端 10 が残る）
    let p = c(&format!(
        r##"{white}<polygon points="20,50 70,50" stroke="#008000" stroke-width="20" stroke-linejoin="round" style="clip-path: inset(0 0 0 50%)"/>"##
    ));
    assert_eq!((p(40, 50), p(76, 50)), (w, green));
    // clipPath の隠れた子の CSS の形は断らない（使わない）
    assert!(
        build(&svg(r##"<clipPath id="c"><rect visibility="hidden" width="5" height="5" style="clip-path: circle(10px)"/><rect width="50" height="50"/></clipPath><rect width="100" height="100" clip-path="url(#c)"/>"##)).is_ok()
    );
    // clipPath の中の hidden な use の CSS の形は断る（参照先が visible なら描く子：ADR-125 (1)。C2b-A・C2c の 2 回目のレビュー）
    assert_eq!(
        not_yet(
            r##"<defs><rect id="r" width="100" height="100" visibility="visible"/></defs><clipPath id="c"><use href="#r" visibility="hidden" style="clip-path: inset(0 50% 0 0)"/></clipPath><rect width="100" height="100" clip-path="url(#c)"/>"##
        ),
        Later::Clip
    );
    // 曲線の線の箱は内側の尖りも入る（自分の線を切らない。Chrome は線の最後の行 62）
    let p = pixel_at(&svg(&format!(
        r##"{white}<path d="M 20 50 A 40 5 0 0 1 100 50" fill="none" stroke="#008000" stroke-width="30" style="clip-path: stroke-box"/>"##
    )));
    let q = pixel_at(&svg(&format!(
        r##"{white}<path d="M 20 50 A 40 5 0 0 1 100 50" fill="none" stroke="#008000" stroke-width="30"/>"##
    )));
    assert!((55..64).all(|y| p(60, y) == q(60, y)));
    // polygon の点の長さが解けなければ描かない（ほかの形と同じ）
    assert_eq!(
        not_yet(r##"<rect width="9" height="9" style="clip-path: polygon(0 0, 1e308in 0, 0 100%)"/>"##),
        Later::Clip
    );
    // -webkit-clip-path を書いた要素は url の clip-path も描かない（勝ち負けが分からない：断る）
    assert_eq!(
        not_yet(
            r##"<clipPath id="c"><rect width="50" height="50"/></clipPath><rect width="100" height="100" style="clip-path: url(#c); -webkit-clip-path: none"/>"##
        ),
        Later::Clip
    );
}

/// C2b-A・C2c の 3 回目のレビューの形（ADR-134）。
#[test]
fn clip_shapes_review3_cases() {
    // 刻みの間の近い 2 つの根の尖りも線の箱に入る（自分の線を切らない：clip のない絵と同じ。Chrome は x = 144 まで描く）
    let page = |clip: &str| {
        format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200"><rect width="200" height="200" fill="white"/><g transform="translate(40 40)"><path d="M2.76 24.59 C98.01 62.28 65.89 46.1 78.99 45.23" fill="none" stroke="#080" stroke-width="68.28"{clip}/></g></svg>"##
        )
    };
    let p = pixel_at(&page(r#" style="clip-path: inset(0)""#));
    let q = pixel_at(&page(""));
    // 線の箱は (40 − 9.80, 40 − 7.16)–(40 + 107.62, 40 + 83.56)：その内は同じ（縁の画素だけが欠ける）
    let mut drawn = 0;
    for y in 33..123 {
        for x in 110..147 {
            assert_eq!(p(x, y), q(x, y), "({x}, {y})");
            drawn += usize::from(q(x, y) != [255, 255, 255, 255] && x >= 120);
        }
    }
    assert!(drawn > 90, "{drawn}");
    // 値の中の注釈に url と書いた形も、線の箱の手間を見積もる（木を作る段の見積もり ≥ 実際：`build` が確かめる）
    let arcs = "A 40 5 0 0 1 100 50 A 40 5 0 0 1 20 50 ".repeat(200);
    for clip in ["circle(/* url */ 50%)", "circle(50%) /* url */ fill-box", "circle(50%) /* url */"] {
        let t = build(&svg(&format!(
            r##"<path d="M 20 50 {arcs}" fill="none" stroke="green" stroke-width="30" style="clip-path: {clip}"/>"##
        )));
        assert!(t.is_ok(), "{clip}");
    }
    // url の clip-path は形と見なさない（線の箱の手間を足さない：形の文書より弧 400 つ分の手間だけ小さい）。escape で書いた
    // url の関数も
    let estimate = |clip: &str| {
        let src = svg(&format!(
            r##"<clipPath id="c"><rect width="9" height="9"/></clipPath><path d="M 20 50 {arcs}" stroke="green" style="clip-path: {clip}"/>"##
        ));
        let d = crate::doc::parse(src.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
        d.estimate_build(&crate::Resources::NONE, &Never).unwrap().work
    };
    let shaped = estimate("circle(50%)");
    for clip in ["url(#c)", "\\75 rl(#c)", "URL( '#c' )", "none"] {
        let e = estimate(clip);
        assert!(e + 400 * crate::cost::SBOX_ARC <= shaped, "{clip}: {e} {shaped}");
    }
}

/// mask のまとめの形と mask-mode（Chrome の値：赤の mask は luminance で 255 − 54、alpha で 0。scratchpad の c2bb-gram。
/// ADR-136）。
#[test]
fn mask_shorthand_and_mode_follow_chrome() {
    let red = |r: u8| -> String {
        let t = ["", " mask-type=\"alpha\""][usize::from(r)];
        format!(
            r##"<rect width="100" height="100" fill="#fff"/><mask id="m" maskUnits="userSpaceOnUse" x="0" y="0" width="100" height="100"{t}><rect width="100" height="50" fill="red"/></mask>"##
        )
    };
    let at = |head: &str, el: &str| pixel_at(&svg(&format!("{head}{el}")))(50, 25)[0];
    let (lum, alpha) = (at(&red(0), r##"<rect width="100" height="100" fill="#008000" mask="url(#m)"/>"##), 0u8);
    assert!((195..=205).contains(&lum), "{lum}");
    for (mask_type, el, want) in [
        // まとめの mode と長い名前の mask-mode は mask-type に勝つ。match-source は mask-type
        (0, r##"<rect width="100" height="100" fill="#008000" style="mask: url(#m) alpha"/>"##, alpha),
        (0, r##"<rect width="100" height="100" fill="#008000" style="mask: url(#m); mask-mode: alpha"/>"##, alpha),
        (1, r##"<rect width="100" height="100" fill="#008000" style="mask: url(#m) luminance"/>"##, lum),
        (1, r##"<rect width="100" height="100" fill="#008000" style="mask: url(#m) match-source"/>"##, alpha),
        (1, r##"<rect width="100" height="100" fill="#008000" mask="url(#m)"/>"##, alpha),
        // 属性の mask もまとめの文法・まとめは mask-mode を初期の値に戻す・mask-mode は層の頭の値
        (0, r##"<rect width="100" height="100" fill="#008000" mask="url(#m) alpha"/>"##, alpha),
        (0, r##"<rect width="100" height="100" fill="#008000" style="mask-mode: alpha; mask: url(#m)"/>"##, lum),
        (
            0,
            r##"<rect width="100" height="100" fill="#008000" style="mask-image: url(#m); mask-mode: alpha, luminance"/>"##,
            alpha,
        ),
        // 層 1 つなら位置・大きさ・繰り返し・箱・合成は効かない。-webkit-mask は古い箱の言葉も受ける
        (
            0,
            r##"<rect width="100" height="100" fill="#008000" style="mask: url(#m) 30px 0 / 20px 20px no-repeat fill-box add"/>"##,
            lum,
        ),
        (0, r##"<rect width="100" height="100" fill="#008000" style="-webkit-mask: url(#m) padding alpha"/>"##, alpha),
        // 壊れた値は宣言ごと捨てる（前の宣言が生きる）・mask-mode: inherit は親の値
        (
            0,
            r##"<rect width="100" height="100" fill="#008000" style="mask: url(#m) alpha; mask: url(#m) bogus"/>"##,
            alpha,
        ),
        (
            0,
            r##"<g style="mask-mode: alpha"><rect width="100" height="100" fill="#008000" style="mask: url(#m); mask-mode: inherit"/></g>"##,
            alpha,
        ),
    ] {
        assert_eq!(at(&red(mask_type), el), want, "{el}");
    }
    // 画像が none の層（まとめの言葉だけ）は mask なし
    for el in [
        r##"<rect width="100" height="100" fill="#008000" style="mask: url(#m); mask: alpha"/>"##,
        r##"<rect width="100" height="100" fill="#008000" style="mask: url(#m); mask-image: none"/>"##,
    ] {
        assert_eq!(pixel_at(&svg(&format!("{}{el}", red(0))))(50, 75)[0], 0, "{el}");
    }
}

/// C2b-B の 1 回目のレビューの形（ADR-137）：属性の mask の単位のない数は描き、位置・大きさの数学の関数と data: の画像の
/// mask はまだ描かない（黙って mask なしにしない）。
#[test]
fn mask_review1_cases() {
    let m = r##"<rect width="100" height="100" fill="#fff"/><mask id="m" maskUnits="userSpaceOnUse" x="0" y="0" width="100" height="100"><rect width="100" height="50" fill="#fff"/></mask>"##;
    for el in [
        r##"<rect width="100" height="100" fill="#008000" mask="url(#m) 10 20"/>"##,
        r##"<rect width="100" height="100" fill="#008000" mask="url(#m) 0 0 / 10 20 alpha"/>"##,
    ] {
        let p = pixel_at(&svg(&format!("{m}{el}")));
        assert_eq!((p(50, 25)[0], p(50, 75)[0]), (0, 255), "{el}");
    }
    for css in [
        "mask: url(#m) calc(10px + 5px)",
        "mask: url(#m) 0 0 / round(up, 5px, 2px)",
        "-webkit-mask: url(#m) min(10px, 5%)",
        "mask: url(&quot;data:image/svg+xml;utf8,%3Csvg xmlns='http://www.w3.org/2000/svg'/%3E&quot;)",
        "-webkit-mask-image: url(&quot;data:image/png;base64,AAAA&quot;)",
        "mask-image: url(data:image/png;base64,AAAA)",
    ] {
        assert_eq!(not_yet(&format!(r##"{m}<rect width="100" height="100" style="{css}"/>"##)), Later::Mask, "{css}");
    }
    assert_eq!(not_yet(&format!(r##"{m}<rect width="100" height="100" mask="url(#m) calc(10)"/>"##)), Later::Mask);
}

/// C2b-B の 2 回目のレビューの形（ADR-138）：url( の関数の余計な字句は宣言ごと捨て（前の宣言が生きる）、mask の
/// light-dark() はまだ描かない。
#[test]
fn mask_review2_cases() {
    let m = r##"<rect width="100" height="100" fill="#fff"/><mask id="A" maskUnits="userSpaceOnUse" x="0" y="0" width="100" height="100"><rect width="50" height="100" fill="#fff"/></mask><mask id="B" maskUnits="userSpaceOnUse" x="0" y="0" width="100" height="100"><rect width="100" height="50" fill="#fff"/></mask>"##;
    let p = pixel_at(&svg(&format!(
        r##"{m}<rect width="100" height="100" fill="#008000" style="mask: url(#A); mask: url('#B' foo)"/>"##
    )));
    assert_eq!((p(25, 75)[0], p(75, 25)[0]), (0, 255));
    for css in [
        "mask: light-dark(url(#B), url(#A))",
        "mask-image: light-dark(url(#B), url(#A))",
        "-webkit-mask: light-dark(url(#B), none) alpha",
    ] {
        assert_eq!(not_yet(&format!(r##"{m}<rect width="100" height="100" style="{css}"/>"##)), Later::Mask, "{css}");
    }
}

/// C2b-B の 3 回目のレビューの形（ADR-139）：url の修飾子つきの mask と、確かめずに受けたまとめから分けた mask-mode が後の
/// mask-image と組む形はまだ描かない（Chrome はまとめごと捨てうる：黙って違う mode にしない）。
#[test]
fn mask_review3_cases() {
    let m = r##"<rect width="100" height="100" fill="#fff"/><mask id="A" maskUnits="userSpaceOnUse" x="0" y="0" width="100" height="100"><rect width="50" height="100" fill="red"/></mask><mask id="B" maskUnits="userSpaceOnUse" x="0" y="0" width="100" height="100"><rect width="100" height="50" fill="red"/></mask>"##;
    for style in [
        "mask: url(#A); mask: url('#B' cross-origin(anonymous))",
        "mask-image: url(#A); mask-image: url('#B' integrity('x'))",
        "mask: url(#B) alpha; mask: url(#B) calc(foo) luminance; mask-image: url(#B)",
        "mask: url(#B) alpha; mask: url(#B) 0 0 / min(foo) luminance; -webkit-mask-image: url(#B)",
        "mask: url(#B) alpha; mask: linear-gradient(foo) luminance; mask-image: url(#B)",
        "mask: url(#B) alpha; mask: image-set(foo); mask-image: url(#B)",
        "mask: url(#B) alpha; -webkit-mask: light-dark(foo) luminance; mask-image: url(#B)",
    ] {
        assert_eq!(
            not_yet(&format!(r##"{m}<rect width="100" height="100" style="{style}"/>"##)),
            Later::Mask,
            "{style}"
        );
    }
    assert_eq!(
        not_yet(&format!(
            r##"{m}<rect width="100" height="100" mask="url(#B) calc(foo) alpha" style="mask-image: url(#B)"/>"##
        )),
        Later::Mask
    );
    assert_eq!(
        not_yet(&format!(
            r##"<style>rect.k{{mask-image:url(#B) !important}}</style>{m}<rect class="k" width="100" height="100" style="mask: url(#B) alpha; mask: url(#B) calc(1px + red) luminance"/>"##
        )),
        Later::Mask
    );
    // mask のない要素・mask の要素を指さない要素は断らない（確かめずに受けたまとめの mode だけが残る。4 回目のレビュー）
    for style in [
        "mask: image-set(foo) luminance; mask-image: none",
        "mask: image-set(foo) luminance; mask-image: url(#nothing)",
        "mask: image-set(foo) luminance; mask-image: url(#r)",
    ] {
        assert!(
            build(&svg(&format!(r##"{m}<rect id="r" width="100" height="100" style="{style}"/>"##))).is_ok(),
            "{style}"
        );
    }
    // clipPath の子は群の mask を使わないので断らない（5 回目のレビュー）
    assert!(
        build(&svg(&format!(
            r##"{m}<clipPath id="cp"><rect width="100" height="50" style="mask: image-set(foo) luminance; mask-image: url(#A)"/></clipPath><rect width="100" height="100" style="clip-path: url(#cp)"/>"##
        )))
        .is_ok()
    );
    // 根の背景：壊れた url の修飾子の宣言は捨て（前の宣言が生きる）、正しい修飾子は描く（Chrome と同じ）
    let root = |style: &str| {
        pixel_at(&format!(r##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10" style="{style}"></svg>"##))(
            5, 5,
        )
    };
    assert_eq!(root("background: #008000; background: url('#x' cross-origin(foo)) #ff0000"), [0, 128, 0, 255]);
    assert_eq!(root("background: #008000; background: url('#x' cross-origin(anonymous)) #ff0000"), [255, 0, 0, 255]);
}

/// グラデーション（Chrome 158 の `--disable-gpu` で撮った値。scratchpad の c3-probe。ADR-114 (1)(2)・ADR-142）：置き場所・
/// href の鎖・stop の currentColor と inherit・退化した形・塗らない場合・不透明度。
#[test]
fn gradients_follow_chrome() {
    let g = r##"<linearGradient id="g" x1="0" x2="1"><stop offset="0" stop-color="#ff0000"/><stop offset="1" stop-color="#0000ff"/></linearGradient>"##;
    let r = r##"<rect width="100" height="100" fill="url(#g) #00ff00"/>"##;
    let at = |body: &str, x: u32, y: u32| pixel_at(&svg(body))(x, y);
    let base = [[241, 0, 14, 255], [190, 0, 65, 255], [126, 0, 128, 255], [63, 0, 193, 255], [12, 0, 244, 255]];
    let row = |body: &str| [5, 25, 50, 75, 95].map(|x| at(body, x, 50));
    let green = [[0, 255, 0, 255]; 5];
    // 使える置き場所：display: none の g の中・symbol・clipPath・mask・pattern・marker・a・グラデーションの中
    for (name, body) in [
        ("defs", format!("<defs>{g}</defs>{r}")),
        ("dn-g", format!(r##"<g style="display:none">{g}</g>{r}"##)),
        ("symbol", format!("<symbol>{g}</symbol>{r}")),
        ("clip", format!(r##"<clipPath id="c">{g}</clipPath>{r}"##)),
        ("mask", format!(r##"<mask id="m">{g}</mask>{r}"##)),
        ("in-grad", format!(r##"<linearGradient id="o">{g}</linearGradient>{r}"##)),
        ("a", format!("<a>{g}</a>{r}")),
    ] {
        assert_eq!(row(&body), base, "{name}");
    }
    // 使えない置き場所は代わりの色（グラデーション自身の display: none・display: none の defs・図形の子・switch の選ばれない枝）
    for (name, body) in [
        ("dn-self", format!("{}{r}", g.replace(r#"id="g""#, r#"id="g" style="display:none""#))),
        ("defs-dn", format!(r##"<defs style="display:none">{g}</defs>{r}"##)),
        ("in-rect", format!(r##"<rect width="0" height="0">{g}</rect>{r}"##)),
        ("switch", format!(r##"<switch><g systemLanguage="xx">{g}</g><g/></switch>{r}"##)),
        ("kind", format!(r##"<rect id="g"/>{r}"##)),
    ] {
        assert_eq!(row(&body), green, "{name}");
    }
    // href の鎖：属性は鎖の先から（種類が違っても共通の属性）、stop は最初に stop を持つもの
    let chain3 = r##"<linearGradient id="c" x1="0" x2="0.5"><stop offset="0" stop-color="#ff0000"/><stop offset="1" stop-color="#0000ff"/></linearGradient><linearGradient id="b" href="#c" spreadMethod="repeat"/><linearGradient id="g" href="#b" x1="0.25"/><rect width="100" height="100" fill="url(#g)"/>"##;
    assert_eq!(
        row(chain3),
        [[199, 0, 57, 255], [250, 0, 5, 255], [249, 0, 5, 255], [250, 0, 5, 255], [46, 0, 209, 255]]
    );
    let own = r##"<linearGradient id="b"><stop offset="0" stop-color="#ff0000"/><stop offset="1" stop-color="#0000ff"/></linearGradient><linearGradient id="g" href="#b"><stop offset="0" stop-color="#00ff00"/><stop offset="1" stop-color="#ffff00"/></linearGradient><rect width="100" height="100" fill="url(#g) #00ff00"/>"##;
    assert_eq!(at(own, 5, 50), [14, 255, 0, 255]);
    // stop のない鎖は代わりの色も使わず塗らない。href の輪はまだ描かない（Chrome はたどり始めた所から戻るまでを使う。G）
    let none = r##"<linearGradient id="g"/><rect width="100" height="100" fill="url(#g) #00ff00"/>"##;
    assert_eq!(at(none, 50, 50), [0, 0, 0, 0]);
    let cycle = r##"<linearGradient id="b" href="#g"/><linearGradient id="g" href="#b"/><rect width="100" height="100" fill="url(#g) #00ff00"/>"##;
    assert_eq!(not_yet(cycle), Later::Gradient);
    // 文脈の塗りのグラデーションはまだ描かない（Chrome は文脈の要素の座標系と箱。G）
    let ctx = r##"<defs><linearGradient id="g"><stop offset="0" stop-color="red"/><stop offset="1" stop-color="blue"/></linearGradient><rect id="r" width="10" height="10" fill="context-fill"/></defs><use href="#r" fill="url(#g)"/>"##;
    assert_eq!(not_yet(ctx), Later::Gradient);
    // stop の currentColor は stop の color、inherit はグラデーションの stop-color。stop-opacity は % も
    let cur = r##"<g color="#ffff00"><linearGradient id="g" x1="0" x2="1"><stop offset="0" stop-color="currentColor" color="#00ffff"/><stop offset="1" stop-color="currentColor"/></linearGradient></g><rect width="100" height="100" fill="url(#g)" color="#ff00ff"/>"##;
    assert_eq!(at(cur, 5, 50), [14, 255, 241, 255]);
    let inh = r##"<linearGradient id="g" x1="0" x2="1" stop-color="#00ff00"><stop offset="0" style="stop-color:inherit"/><stop offset="1" stop-color="#0000ff"/></linearGradient><rect width="100" height="100" fill="url(#g)"/>"##;
    assert_eq!(at(inh, 5, 50), [0, 241, 14, 255]);
    let op = r##"<linearGradient id="g" x1="0" x2="1"><stop offset="0" stop-color="#ff0000" stop-opacity=".5"/><stop offset="1" stop-color="#0000ff" style="stop-opacity:25%"/></linearGradient><rect width="100" height="100" fill="url(#g)"/>"##;
    // Chrome は乗算しない (126, 0, 129, 95)：乗算済みで (47, 0, 48, 95)
    let px = at(op, 50, 50);
    assert!(px[3] == 95 && px[0].abs_diff(47) <= 1 && px[2].abs_diff(48) <= 1, "{px:?}");
    // 退化した形：pad は最後の stop、repeat・reflect は stop の平均の色（積分）
    let same = |spread: &str, stops: &str| {
        format!(
            r##"<linearGradient id="g" x1=".5" x2=".5" spreadMethod="{spread}">{stops}</linearGradient><rect width="100" height="100" fill="url(#g)"/>"##
        )
    };
    let rgb = r##"<stop offset="0" stop-color="#ff0000"/><stop offset=".25" stop-color="#00ff00"/><stop offset="1" stop-color="#0000ff"/>"##;
    assert_eq!(at(&same("pad", rgb), 50, 50), [0, 0, 255, 255]);
    assert_eq!(at(&same("repeat", rgb), 50, 50), [32, 128, 96, 255]);
    let two = r##"<stop offset=".5" stop-color="#ff0000"/><stop offset=".75" stop-color="#0000ff"/>"##;
    assert_eq!(at(&same("reflect", two), 50, 50), [159, 0, 96, 255]);
    // 逆にできない gradientTransform と objectBoundingBox の高さ 0 は代わりの色（なければ塗らない。stop 1 つも）
    let gt = g.replace(r#"x1="0""#, r#"gradientTransform="scale(0)" x1="0""#);
    assert_eq!(at(&format!("{gt}{r}"), 50, 50), [0, 255, 0, 255]);
    assert_eq!(at(&format!(r##"{gt}<rect width="100" height="100" fill="url(#g)"/>"##), 50, 50), [0, 0, 0, 0]);
    let line =
        |paint: &str| format!(r##"{g}<line x1="0" y1="50" x2="100" y2="50" stroke="{paint}" stroke-width="40"/>"##);
    assert_eq!(at(&line("url(#g) #00ff00"), 50, 50), [0, 255, 0, 255]);
    assert_eq!(at(&line("url(#g)"), 50, 50), [0, 0, 0, 0]);
    // em と % は グラデーションの要素の文字の大きさと表示の領域。CSS の transform は gradientTransform に勝つ
    let em = r##"<linearGradient id="g" gradientUnits="userSpaceOnUse" x1="0" x2="5em" style="font-size:10px"><stop offset="0" stop-color="#ff0000"/><stop offset="1" stop-color="#0000ff"/></linearGradient><rect width="100" height="100" fill="url(#g)" style="font-size:20px"/>"##;
    assert_eq!(at(em, 5, 50), [227, 0, 28, 255]);
    let css = g.replace(r#"x1="0""#, r#"gradientTransform="rotate(90 .5 .5)" style="transform:none" x1="0""#);
    assert_eq!(row(&format!("{css}{r}")), base);
    // fill-opacity と opacity（α を先に 8 ビットにする。opacity は α に畳む）
    let fo = format!(r##"{g}<rect width="100" height="100" fill="url(#g)" fill-opacity=".5" opacity=".5"/>"##);
    let p = pixel_at(&svg(&fo));
    assert_eq!(p(5, 50)[3], 64);
}

/// C3 の 1 回目のレビューの照らし（ADR-143。値は Chrome の乗算済みの画素で、±1 まで）：鎖の長さは頭の文脈・none の変形は
/// 書いていない・個別の変形・壊れた値も書いたもの・退化の閾値と判定・焦点が縁の上・linearRGB の平均は sRGB・offset の注釈。
#[test]
fn gradients_follow_chrome_review1() {
    let near = |a: [u8; 4], b: [u8; 4]| a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 1);
    let h = |w: u32, ht: u32, extra: &str, body: &str| {
        format!(r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{ht}" {extra}>{body}</svg>"##)
    };
    let s3 = r##"<stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/>"##;
    let s2 = r##"<stop offset="0" stop-color="red"/><stop offset="1" stop-color="blue"/>"##;
    type Case<'a> = (&'a str, String, (u32, u32), [u8; 4]);
    let cases: Vec<Case<'_>> = vec![
        (
            "鎖の em は頭の文字の大きさ",
            h(
                200,
                100,
                "",
                &format!(
                    r##"<linearGradient id="b" gradientUnits="userSpaceOnUse" x2="5em" style="font-size:10px">{s2}</linearGradient><g font-size="30"><linearGradient id="a" href="#b"/></g><rect width="200" height="100" fill="url(#a)"/>"##
                ),
            ),
            (60, 25),
            [152, 0, 103, 255],
        ),
        (
            "none の変形は書いていない",
            h(
                200,
                100,
                "",
                &format!(
                    r##"<linearGradient id="b" gradientTransform="rotate(90 0.5 0.5)">{s2}</linearGradient><linearGradient id="a" href="#b" style="transform:none"/><rect width="200" height="100" fill="url(#a)"/>"##
                ),
            ),
            (10, 60),
            [100, 0, 154, 255],
        ),
        (
            "空の gradientTransform も",
            h(
                200,
                100,
                "",
                &format!(
                    r##"<linearGradient id="b" gradientTransform="rotate(90 0.5 0.5)">{s2}</linearGradient><linearGradient id="a" href="#b" gradientTransform=""/><rect width="200" height="100" fill="url(#a)"/>"##
                ),
            ),
            (10, 60),
            [100, 0, 154, 255],
        ),
        (
            "個別の rotate",
            h(
                200,
                100,
                "",
                &format!(
                    r##"<linearGradient id="a" style="rotate:90deg">{s2}</linearGradient><rect width="200" height="100" fill="url(#a)"/>"##
                ),
            ),
            (10, 60),
            [100, 0, 154, 255],
        ),
        (
            "個別の translate",
            h(
                200,
                100,
                "",
                &format!(
                    r##"<linearGradient id="a" style="translate:0.5px">{s2}</linearGradient><rect width="200" height="100" fill="url(#a)"/>"##
                ),
            ),
            (50, 50),
            [255, 0, 0, 255],
        ),
        (
            "壊れた x2 は既定の値",
            h(
                200,
                20,
                "",
                &format!(
                    r##"<linearGradient id="b" x2="0.3">{s2}</linearGradient><linearGradient id="a" href="#b" x2="foo"/><rect width="200" height="20" fill="url(#a)"/>"##
                ),
            ),
            (60, 10),
            [178, 0, 77, 255],
        ),
        (
            "壊れた gradientUnits は objectBoundingBox",
            h(
                200,
                20,
                "",
                &format!(
                    r##"<linearGradient id="b" gradientUnits="userSpaceOnUse" x2="60">{s2}</linearGradient><linearGradient id="a" href="#b" gradientUnits="foo"/><rect width="200" height="20" fill="url(#a)"/>"##
                ),
            ),
            (60, 10),
            [253, 0, 1, 255],
        ),
        (
            "壊れた spreadMethod は pad",
            h(
                200,
                20,
                "",
                &format!(
                    r##"<linearGradient id="b" spreadMethod="repeat" x2="0.3">{s2}</linearGradient><linearGradient id="a" href="#b" spreadMethod="Repeat"/><rect width="200" height="20" fill="url(#a)"/>"##
                ),
            ),
            (60, 10),
            [0, 0, 255, 255],
        ),
        (
            "壊れた r は 50%",
            h(
                200,
                100,
                "",
                &format!(
                    r##"<radialGradient id="b" r="0.2">{s3}</radialGradient><radialGradient id="a" href="#b" r="x"/><rect width="200" height="100" fill="url(#a)"/>"##
                ),
            ),
            (89, 25),
            [0, 254, 0, 255],
        ),
        (
            "壊れた fx は 50%（cx でない）",
            h(
                200,
                100,
                "",
                &format!(
                    r##"<radialGradient id="b" fx="0.2">{s3}</radialGradient><radialGradient id="a" href="#b" fx="x"/><rect width="200" height="100" fill="url(#a)"/>"##
                ),
            ),
            (20, 50),
            [0, 104, 150, 255],
        ),
        (
            "r = 0 で fr > 0 は逆向きの円",
            h(
                200,
                100,
                "",
                &format!(
                    r##"<radialGradient id="g" r="0" fr="0.3">{s3}</radialGradient><rect width="200" height="100" fill="url(#g)"/>"##
                ),
            ),
            (10, 10),
            [255, 0, 0, 255],
        ),
        (
            "r = 0 で焦点が違えば塗らない",
            h(
                200,
                100,
                "",
                &format!(
                    r##"<radialGradient id="g" r="0" fx="0.2">{s3}</radialGradient><rect width="200" height="100" fill="url(#g)"/>"##
                ),
            ),
            (50, 50),
            [0, 0, 0, 0],
        ),
        (
            "同心で fr = r の repeat は平均",
            h(
                200,
                100,
                "",
                &format!(
                    r##"<radialGradient id="g" fr="0.3" r="0.3" spreadMethod="repeat">{s3}</radialGradient><rect width="200" height="100" fill="url(#g)"/>"##
                ),
            ),
            (100, 50),
            [64, 128, 64, 255],
        ),
        (
            "linearRGB の平均も sRGB",
            h(
                200,
                100,
                "",
                r##"<linearGradient id="g" x1="0.5" x2="0.5" spreadMethod="repeat" color-interpolation="linearRGB"><stop offset="0.1" stop-color="red"/><stop offset="0.5" stop-color="lime" stop-opacity="0.3"/><stop offset="0.8" stop-color="blue"/></linearGradient><rect width="200" height="100" fill="url(#g)"/>"##,
            ),
            (50, 50),
            [58, 67, 67, 193],
        ),
        (
            "1/32768 より短い線形は退化",
            h(
                200,
                100,
                "",
                &format!(
                    r##"<linearGradient id="g" x1="0.5" x2="0.50001">{s3}</linearGradient><rect width="200" height="100" fill="url(#g)"/>"##
                ),
            ),
            (20, 50),
            [0, 0, 255, 255],
        ),
        (
            "ほぼ同心で fr = r は同心",
            h(
                200,
                100,
                "",
                &format!(
                    r##"<radialGradient id="g" r="0.3" fx="0.50001" fr="0.3">{s3}</radialGradient><rect width="200" height="100" fill="url(#g)"/>"##
                ),
            ),
            (0, 0),
            [0, 0, 255, 255],
        ),
        (
            "焦点がほぼ縁の上（中）",
            h(
                200,
                200,
                "",
                &format!(
                    r##"<radialGradient id="g" fx="-0.0001" fy="0.5">{s3}</radialGradient><rect width="200" height="200" fill="url(#g)"/>"##
                ),
            ),
            (100, 100),
            [0, 253, 1, 255],
        ),
        (
            "焦点がほぼ縁の上（隅）",
            h(
                200,
                200,
                "",
                &format!(
                    r##"<radialGradient id="g" fx="-0.0001" fy="0.5">{s3}</radialGradient><rect width="200" height="200" fill="url(#g)"/>"##
                ),
            ),
            (0, 0),
            [0, 0, 255, 255],
        ),
        (
            "大きな座標の放射の桁落ち",
            h(
                400,
                200,
                r#"viewBox="1000 0 400 200""#,
                r##"<radialGradient id="g" gradientUnits="userSpaceOnUse" cx="1300.3" cy="100" r="300.3" fx="1000" fy="100"><stop offset="0" stop-color="red"/><stop offset="1" stop-color="blue"/></radialGradient><rect x="1000" width="400" height="200" fill="url(#g)"/>"##,
            ),
            (300, 40),
            [122, 0, 132, 255],
        ),
        (
            "offset の CSS の注釈は壊れた値",
            h(
                100,
                10,
                "",
                r##"<linearGradient id="g"><stop offset="0" stop-color="red"/><stop offset="/**/0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient><rect width="100" height="10" fill="url(#g)"/>"##,
            ),
            (50, 5),
            [0, 126, 129, 255],
        ),
    ];
    for (name, doc, (x, y), want) in cases {
        let got = pixel_at(&doc)(x, y);
        assert!(near(got, want), "{name}: {got:?} != {want:?}");
    }
    // 2 段の stop-color: inherit はまだ描かない（G）
    let two = String::from(
        r##"<g style="stop-color:lime"><linearGradient id="g" style="stop-color:inherit"><stop offset="0" style="stop-color:inherit"/><stop offset="1" stop-color="blue"/></linearGradient></g><rect width="100" height="100" fill="url(#g)"/>"##,
    );
    assert_eq!(not_yet(&two), Later::Gradient);
    // 層の中のディザの位置は層の矩形の左上から（opacity の群。Chrome と同じ）：原点が 8 の倍数だけずれた群は同じ画素
    let layer = |x: u32| {
        svg(&format!(
            r##"<linearGradient id="g" gradientUnits="userSpaceOnUse" x1="0" x2="64"><stop offset="0" stop-color="#ff0000"/><stop offset="1" stop-color="#0000ff"/></linearGradient><g opacity="0.999" transform="translate({x} 0)"><rect width="64" height="16" fill="url(#g)"/><rect width="64" height="16" fill="url(#g)" fill-opacity="0.001"/></g>"##
        ))
    };
    let (a, b) = (pixel_at(&layer(3)), pixel_at(&layer(11)));
    for y in 0..16 {
        for x in 0..64 {
            assert_eq!(a(x + 3, y), b(x + 11, y), "{x} {y}");
        }
    }
}

/// C3 の 2 回目のレビューの照らし（ADR-144。値は Chrome の乗算済みの画素で、±1 まで）：view-box でない transform-box の
/// 原点・offset がみな 1 の pad・stop 1 つの円錐・stop 0 の代わりの色の順・f32 の空の箱・グラデーションの子を通る参照・使わない
/// グラデーションの 2 段の inherit。
#[test]
fn gradients_follow_chrome_review2() {
    let near = |a: [u8; 4], b: [u8; 4]| a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 1);
    let red = [255, 0, 0, 255];
    type Case = (&'static str, &'static str, (u32, u32), [u8; 4]);
    let cases: [Case; 14] = [
        (
            "transform-box: fill-box の原点は大きさ 0 の箱",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60" viewBox="0 0 120 60"><style>* { transform-box: fill-box; transform-origin: center; }</style><defs><linearGradient id="paint0" x1="0" y1="0" x2="1" y2="0" gradientUnits="userSpaceOnUse" gradientTransform="translate(10 30) rotate(-20) scale(100 100)"><stop stop-color="#FF5C00"/><stop offset="1" stop-color="#2D00F7"/></linearGradient></defs><rect x="5" y="5" width="110" height="50" rx="8" fill="url(#paint0)"/></svg>"##,
            (10, 30),
            [254, 91, 0, 255],
        ),
        (
            "同（真ん中）",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60" viewBox="0 0 120 60"><style>* { transform-box: fill-box; transform-origin: center; }</style><defs><linearGradient id="paint0" x1="0" y1="0" x2="1" y2="0" gradientUnits="userSpaceOnUse" gradientTransform="translate(10 30) rotate(-20) scale(100 100)"><stop stop-color="#FF5C00"/><stop offset="1" stop-color="#2D00F7"/></linearGradient></defs><rect x="5" y="5" width="110" height="50" rx="8" fill="url(#paint0)"/></svg>"##,
            (60, 30),
            [155, 48, 116, 255],
        ),
        (
            "offset がみな 1 の pad は最後の stop",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="130" height="70"><linearGradient id="g2" x1="0" x2="0.5"><stop offset="1" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient><rect width="60" height="60" fill="url(#g2)"/></svg>"##,
            (45, 30),
            [0, 0, 255, 255],
        ),
        (
            "3 つとも 1",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="130" height="70"><linearGradient id="g2" x1="0" x2="0.5"><stop offset="1" stop-color="lime"/><stop offset="1" stop-color="blue"/><stop offset="1" stop-color="red"/></linearGradient><rect width="60" height="60" fill="url(#g2)"/></svg>"##,
            (45, 30),
            [255, 0, 0, 255],
        ),
        (
            "x1 = 2",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="130" height="70"><linearGradient id="g2" x1="2"><stop offset="1" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient><rect width="60" height="60" fill="url(#g2)"/></svg>"##,
            (45, 30),
            [0, 0, 255, 255],
        ),
        (
            "stop 1 つの放射は円錐の内だけ",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="130" height="70"><radialGradient id="g" gradientUnits="userSpaceOnUse" cx="100" cy="1" fx="0" r="20"><stop offset="0" stop-color="blue"/></radialGradient><circle cx="4" cy="9" r="48" fill="url(#g)"/></svg>"##,
            (0, 0),
            [0, 0, 0, 0],
        ),
        (
            "stop 1 つで半径がともに 0",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="130" height="70"><radialGradient id="g" r="0" fx="0.2"><stop offset="0.3" stop-color="blue"/></radialGradient><rect width="100" height="50" fill="url(#g)"/></svg>"##,
            (50, 25),
            [0, 0, 0, 0],
        ),
        (
            "stop 0 でも逆にできない変形は代わりの色",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><linearGradient id="g" gradientTransform="scale(0)"/><rect width="40" height="20" fill="url(#g) red"/></svg>"##,
            (20, 10),
            red,
        ),
        (
            "stop 0 でも空の箱は代わりの色",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><linearGradient id="g"/><line x1="0" y1="10" x2="40" y2="10" stroke="url(#g) red" stroke-width="10"/></svg>"##,
            (20, 10),
            red,
        ),
        (
            "f32 で空の箱は塗らない",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="40"><defs><linearGradient id="g"><stop offset="0" stop-color="#ff0000"/><stop offset="1" stop-color="#0000ff"/></linearGradient></defs><path d="M10 20H90.0V20.0000003" fill="none" stroke="url(#g)" stroke-width="8"/><path d="M10 32.0000001L90 32" fill="none" stroke="url(#g) #00ff00" stroke-width="4"/></svg>"##,
            (50, 20),
            [0, 0, 0, 0],
        ),
        (
            "f32 で空の箱は代わりの色",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="40"><defs><linearGradient id="g"><stop offset="0" stop-color="#ff0000"/><stop offset="1" stop-color="#0000ff"/></linearGradient></defs><path d="M10 20H90.0V20.0000003" fill="none" stroke="url(#g)" stroke-width="8"/><path d="M10 32.0000001L90 32" fill="none" stroke="url(#g) #00ff00" stroke-width="4"/></svg>"##,
            (50, 32),
            [0, 255, 0, 255],
        ),
        (
            "グラデーションの子の参照は輪でない",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="40"><linearGradient id="b"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/><rect fill="url(#a)" width="5" height="5"/></linearGradient><linearGradient id="a" href="#b"/><rect width="100" height="40" fill="url(#a) yellow"/></svg>"##,
            (5, 20),
            [227, 28, 0, 255],
        ),
        (
            "グラデーションの子の use も",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="40"><linearGradient id="a"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/><use href="#x"/></linearGradient><g id="x"><rect width="100" height="40" fill="url(#a) yellow"/></g></svg>"##,
            (5, 20),
            [227, 28, 0, 255],
        ),
        (
            "使わないグラデーションの 2 段の inherit で断らない",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><defs><linearGradient id="unused" style="stop-color:inherit"><stop offset="0" stop-color="inherit"/></linearGradient></defs><rect width="40" height="20" fill="red"/></svg>"##,
            (20, 10),
            red,
        ),
    ];
    for (name, doc, (x, y), want) in cases {
        let got = pixel_at(doc)(x, y);
        assert!(near(got, want), "{name}: {got:?} != {want:?}");
    }
    // 半透明の stop 1 つもディザを掛ける（同じ色の stop 2 つと同じ画素。Chrome と同じ）
    let one = pixel_at(&svg(
        r##"<linearGradient id="g"><stop offset="0.3" stop-color="#ff8040" stop-opacity="0.3"/></linearGradient><rect width="64" height="16" fill="url(#g)"/>"##,
    ));
    let two = pixel_at(&svg(
        r##"<linearGradient id="g"><stop offset="0" stop-color="#ff8040" stop-opacity="0.3"/><stop offset="1" stop-color="#ff8040" stop-opacity="0.3"/></linearGradient><rect width="64" height="16" fill="url(#g)"/>"##,
    ));
    for y in 0..16 {
        for x in 0..64 {
            assert_eq!(one(x, y), two(x, y), "{x} {y}");
        }
    }
    assert_ne!(one(0, 0), one(1, 0));
}

/// C3 の 3 回目のレビューの照らし（ADR-145。値は Chrome の乗算済みの画素で、±1 まで）：transform-box の原点の形・`transform: inherit`
/// の「書いた」・グラデーション自身の効果の参照。決まらない変形はその変形を使う塗りだけを断る。
#[test]
fn gradients_follow_chrome_review3() {
    let near = |a: [u8; 4], b: [u8; 4]| a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 1);
    type Case = (&'static str, &'static str, (u32, u32), [u8; 4]);
    let cases: [Case; 16] = [
        (
            "fill-box と長さの原点",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><style>linearGradient{transform-box:fill-box;transform-origin:30px 10px}</style><linearGradient id="g" gradientUnits="userSpaceOnUse" x2="120" gradientTransform="rotate(30)"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient><rect width="120" height="60" fill="url(#g)"/></svg>"##,
            (10, 10),
            [198, 56, 0, 255],
        ),
        (
            "fill-box と長さの原点",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><style>linearGradient{transform-box:fill-box;transform-origin:30px 10px}</style><linearGradient id="g" gradientUnits="userSpaceOnUse" x2="120" gradientTransform="rotate(30)"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient><rect width="120" height="60" fill="url(#g)"/></svg>"##,
            (60, 30),
            [0, 226, 28, 255],
        ),
        (
            "view-box の % の原点",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><style>linearGradient{transform-box:view-box;transform-origin:50% 50%}</style><linearGradient id="g" gradientUnits="userSpaceOnUse" x2="120" gradientTransform="rotate(30)"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient><rect width="120" height="60" fill="url(#g)"/></svg>"##,
            (10, 10),
            [223, 31, 0, 255],
        ),
        (
            "view-box の % の原点",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><style>linearGradient{transform-box:view-box;transform-origin:50% 50%}</style><linearGradient id="g" gradientUnits="userSpaceOnUse" x2="120" gradientTransform="rotate(30)"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient><rect width="120" height="60" fill="url(#g)"/></svg>"##,
            (60, 30),
            [0, 252, 3, 255],
        ),
        (
            "fill-box の % の平行移動は 0",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><style>linearGradient{transform-box:fill-box;transform:translate(50%,10px) rotate(20deg)}</style><linearGradient id="g" gradientUnits="userSpaceOnUse" x2="120"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient><rect width="120" height="60" fill="url(#g)"/></svg>"##,
            (10, 10),
            [212, 42, 0, 255],
        ),
        (
            "fill-box の % の平行移動は 0",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><style>linearGradient{transform-box:fill-box;transform:translate(50%,10px) rotate(20deg)}</style><linearGradient id="g" gradientUnits="userSpaceOnUse" x2="120"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient><rect width="120" height="60" fill="url(#g)"/></svg>"##,
            (60, 30),
            [0, 238, 16, 255],
        ),
        (
            "objectBoundingBox と fill-box の % の原点",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><style>linearGradient{transform-box:fill-box;transform-origin:50% 50%}</style><linearGradient id="g" gradientTransform="rotate(30)"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient><rect x="10" y="5" width="100" height="50" fill="url(#g)"/></svg>"##,
            (10, 10),
            [224, 30, 0, 255],
        ),
        (
            "objectBoundingBox と fill-box の % の原点",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><style>linearGradient{transform-box:fill-box;transform-origin:50% 50%}</style><linearGradient id="g" gradientTransform="rotate(30)"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient><rect x="10" y="5" width="100" height="50" fill="url(#g)"/></svg>"##,
            (60, 30),
            [0, 157, 98, 255],
        ),
        (
            "透視のない 3 次元と % の原点",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><style>linearGradient{transform-box:fill-box;transform-origin:50% 50% 20px;transform:rotateY(40deg) rotate(10deg)}</style><linearGradient id="g" gradientUnits="userSpaceOnUse" x2="120"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient><rect width="120" height="60" fill="url(#g)"/></svg>"##,
            (10, 10),
            [119, 135, 0, 255],
        ),
        (
            "透視のない 3 次元と % の原点",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><style>linearGradient{transform-box:fill-box;transform-origin:50% 50% 20px;transform:rotateY(40deg) rotate(10deg)}</style><linearGradient id="g" gradientUnits="userSpaceOnUse" x2="120"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient><rect width="120" height="60" fill="url(#g)"/></svg>"##,
            (60, 30),
            [0, 86, 168, 255],
        ),
        (
            "transform: inherit の % の平行移動",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><g style="transform:translateX(30%)"><linearGradient id="g" gradientUnits="userSpaceOnUse" x2="120" style="transform:inherit"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient></g><rect width="120" height="60" fill="url(#g)"/></svg>"##,
            (36, 30),
            [253, 2, 0, 255],
        ),
        (
            "transform: inherit の % の平行移動",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><g style="transform:translateX(30%)"><linearGradient id="g" gradientUnits="userSpaceOnUse" x2="120" style="transform:inherit"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient></g><rect width="120" height="60" fill="url(#g)"/></svg>"##,
            (60, 2),
            [151, 104, 0, 255],
        ),
        (
            "transform: inherit の恒等は書いた変形",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><linearGradient id="b" gradientTransform="rotate(90 .5 .5)"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient><g style="transform:translate(0)"><linearGradient id="a" href="#b" style="transform:inherit"/></g><rect width="120" height="60" fill="url(#a)"/></svg>"##,
            (60, 2),
            [0, 253, 2, 255],
        ),
        (
            "transform: inherit の scale(1)",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><linearGradient id="b" gradientTransform="rotate(90 .5 .5)"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient><g style="transform:scale(1)"><linearGradient id="a" href="#b" style="transform:inherit"/></g><rect width="120" height="60" fill="url(#a)"/></svg>"##,
            (60, 2),
            [0, 253, 2, 255],
        ),
        (
            "グラデーション自身の mask は輪を作らない",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><linearGradient id="g" mask="url(#m)"><stop offset="0" stop-color="white"/><stop offset="0.5" stop-color="gray"/><stop offset="1" stop-color="black"/></linearGradient><mask id="m"><rect width="120" height="60" fill="url(#g)"/></mask><rect width="120" height="60" fill="#0066ff" mask="url(#m)"/></svg>"##,
            (5, 30),
            [0, 98, 244, 244],
        ),
        (
            "グラデーション自身の mask は輪を作らない",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><linearGradient id="g" mask="url(#m)"><stop offset="0" stop-color="white"/><stop offset="0.5" stop-color="gray"/><stop offset="1" stop-color="black"/></linearGradient><mask id="m"><rect width="120" height="60" fill="url(#g)"/></mask><rect width="120" height="60" fill="#0066ff" mask="url(#m)"/></svg>"##,
            (60, 30),
            [0, 51, 127, 127],
        ),
    ];
    for (name, doc, (x, y), want) in cases {
        let got = pixel_at(doc)(x, y);
        assert!(near(got, want), "{name}: {got:?} != {want:?}");
    }
    // 決まらない変形：直接書いた -webkit-transform-origin-x（Chrome は描くが、まだ描かない）。透視の項は 4 × 4 で描く（ADR-146）
    let s3 = r##"<stop offset="0" stop-color="red"/><stop offset="1" stop-color="blue"/>"##;
    let webkit = format!(
        r##"<linearGradient id="g" gradientUnits="userSpaceOnUse" x2="120" style="-webkit-transform-origin-x:60px;transform:rotate(30deg)">{s3}</linearGradient><rect width="100" height="60" fill="url(#g)"/>"##
    );
    assert_eq!(not_yet(&webkit), Later::TransformBox);
    // 使わないグラデーションの決まらない変形では断らない
    let unused = format!(
        r##"<linearGradient id="g" style="-webkit-transform-origin-x:60px;transform:rotate(30deg)">{s3}</linearGradient><rect width="100" height="60" fill="red"/>"##
    );
    assert_eq!(pixel_at(&svg(&unused))(50, 30), [255, 0, 0, 255]);
}

/// C3 の 4 回目のレビューの照らし（ADR-146。値は Chrome の乗算済みの画素で、±1 まで）：view-box でない参照の箱の変形を計算した値の
/// 部品から 4 × 4 で作り直す（透視・原点の z・あふれ）・エスケープした none・view-box の箱は計算した変形の解けなさだけで断る・
/// グラデーション自身の filter・clip-path。
#[test]
fn gradients_follow_chrome_review4() {
    let near = |a: [u8; 4], b: [u8; 4]| a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 1);
    type Case = (&'static str, &'static str, (u32, u32), [u8; 4]);
    let cases: [Case; 15] = [
        (
            "fill-box の透視と原点の z（4 × 4 で付け替える）",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><style>linearGradient{transform-box:fill-box;transform-origin:50% 50% 20px;transform:perspective(100px) rotate(10deg)}</style><linearGradient id="g" gradientUnits="userSpaceOnUse" x2="120"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient><rect width="120" height="60" fill="url(#g)"/></svg>"##,
            (10, 10),
            [203, 51, 0, 255],
        ),
        (
            "fill-box の透視と原点の z（4 × 4 で付け替える）",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><style>linearGradient{transform-box:fill-box;transform-origin:50% 50% 20px;transform:perspective(100px) rotate(10deg)}</style><linearGradient id="g" gradientUnits="userSpaceOnUse" x2="120"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient><rect width="120" height="60" fill="url(#g)"/></svg>"##,
            (60, 30),
            [0, 234, 20, 255],
        ),
        (
            "fill-box の透視と原点の z（4 × 4 で付け替える）",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><style>linearGradient{transform-box:fill-box;transform-origin:50% 50% 20px;transform:perspective(100px) rotate(10deg)}</style><linearGradient id="g" gradientUnits="userSpaceOnUse" x2="120"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient><rect width="120" height="60" fill="url(#g)"/></svg>"##,
            (100, 50),
            [0, 52, 203, 255],
        ),
        (
            "fill-box の matrix3d の透視と % の原点",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><style>linearGradient{transform-box:fill-box;transform-origin:50% 50%;transform:matrix3d(1,0,0,0.002, 0,1,0,0.001, 0,0,1,0, 0,0,0,1)}</style><linearGradient id="g" gradientUnits="userSpaceOnUse" x2="120"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient><rect width="120" height="60" fill="url(#g)"/></svg>"##,
            (0, 59),
            [253, 2, 0, 255],
        ),
        (
            "fill-box の matrix3d の透視と % の原点",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><style>linearGradient{transform-box:fill-box;transform-origin:50% 50%;transform:matrix3d(1,0,0,0.002, 0,1,0,0.001, 0,0,1,0, 0,0,0,1)}</style><linearGradient id="g" gradientUnits="userSpaceOnUse" x2="120"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient><rect width="120" height="60" fill="url(#g)"/></svg>"##,
            (60, 30),
            [0, 253, 2, 255],
        ),
        (
            "fill-box の matrix3d の透視と % の原点",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><style>linearGradient{transform-box:fill-box;transform-origin:50% 50%;transform:matrix3d(1,0,0,0.002, 0,1,0,0.001, 0,0,1,0, 0,0,0,1)}</style><linearGradient id="g" gradientUnits="userSpaceOnUse" x2="120"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient><rect width="120" height="60" fill="url(#g)"/></svg>"##,
            (119, 54),
            [0, 2, 253, 255],
        ),
        (
            "inherit したエスケープの none は書いていない",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="80"><linearGradient id="b" gradientTransform="rotate(90 .5 .5)"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient><g style="transform:n\6f ne"><linearGradient id="g" href="#b" style="transform:inherit"/></g><rect width="120" height="80" fill="url(#g)"/></svg>"##,
            (60, 2),
            [239, 16, 0, 255],
        ),
        (
            "直接書いたエスケープの none",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="80"><linearGradient id="b" gradientTransform="rotate(90 .5 .5)"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient><linearGradient id="g" href="#b" style="transform:n\6f ne"/><rect width="120" height="80" fill="url(#g)"/></svg>"##,
            (60, 2),
            [239, 16, 0, 255],
        ),
        (
            "view-box の 3 次元と % の平行移動",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><linearGradient id="g" gradientUnits="userSpaceOnUse" x2="120" style="transform:translate3d(10%,0,0) rotateY(20deg)"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient><rect width="120" height="60" fill="url(#g)"/></svg>"##,
            (100, 50),
            [0, 109, 145, 255],
        ),
        (
            "解けない原点でも恒等の変形は断らない",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><linearGradient id="b" gradientTransform="rotate(90 .5 .5)"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient><linearGradient id="g" href="#b" style="-webkit-transform-origin-x:60px;transform:scale(1)"/><rect width="120" height="60" fill="url(#g)"/></svg>"##,
            (60, 30),
            [0, 253, 2, 255],
        ),
        (
            "fill-box のあふれる変形も描く",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><style>linearGradient{transform-box:fill-box;transform-origin:50% 50%;transform:matrix(1e307,0,0,1,0,0)}</style><linearGradient id="g" gradientUnits="userSpaceOnUse" x2="120"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient><rect width="120" height="60" fill="url(#g) yellow"/></svg>"##,
            (100, 50),
            [255, 0, 0, 255],
        ),
        (
            "グラデーション自身の filter は輪を作らない",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><linearGradient id="g" filter="url(#f)"><stop offset="0" stop-color="white"/><stop offset="0.5" stop-color="gray"/><stop offset="1" stop-color="black"/></linearGradient><filter id="f"><feImage href="#r"/></filter><rect id="r" width="120" height="60" fill="url(#g)"/></svg>"##,
            (5, 30),
            [244, 244, 244, 255],
        ),
        (
            "グラデーション自身の filter は輪を作らない",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><linearGradient id="g" filter="url(#f)"><stop offset="0" stop-color="white"/><stop offset="0.5" stop-color="gray"/><stop offset="1" stop-color="black"/></linearGradient><filter id="f"><feImage href="#r"/></filter><rect id="r" width="120" height="60" fill="url(#g)"/></svg>"##,
            (60, 30),
            [127, 127, 127, 255],
        ),
        (
            "グラデーション自身の clip-path は輪を作らない",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><linearGradient id="g" clip-path="url(#c)"><stop offset="0" stop-color="white"/><stop offset="0.5" stop-color="gray"/><stop offset="1" stop-color="black"/></linearGradient><clipPath id="c"><use href="#r"/></clipPath><rect id="r" width="120" height="60" fill="url(#g)"/><rect width="60" height="60" fill="red" clip-path="url(#c)"/></svg>"##,
            (5, 30),
            [255, 0, 0, 255],
        ),
        (
            "グラデーション自身の clip-path は輪を作らない",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><linearGradient id="g" clip-path="url(#c)"><stop offset="0" stop-color="white"/><stop offset="0.5" stop-color="gray"/><stop offset="1" stop-color="black"/></linearGradient><clipPath id="c"><use href="#r"/></clipPath><rect id="r" width="120" height="60" fill="url(#g)"/><rect width="60" height="60" fill="red" clip-path="url(#c)"/></svg>"##,
            (60, 30),
            [127, 127, 127, 255],
        ),
    ];
    for (name, doc, (x, y), want) in cases {
        let got = pixel_at(doc)(x, y);
        assert!(near(got, want), "{name}: {got:?} != {want:?}");
    }
    // 決まらない変形でも、objectBoundingBox の空の箱は変形に依らず代わりの色
    let line = r##"<linearGradient id="g" style="-webkit-transform-origin-x:60px;transform:rotate(30deg)"><stop offset="0" stop-color="red"/><stop offset="1" stop-color="blue"/></linearGradient><line x1="0" y1="50" x2="100" y2="50" stroke="url(#g) #00ff00" stroke-width="20"/>"##;
    assert_eq!(pixel_at(&svg(line))(50, 50), [0, 255, 0, 255]);
}

/// C3 の 5 回目のレビューの照らし（ADR-147。値は Chrome の乗算済みの画素で、±1 まで）：view-box でない箱で作り直す個別の変形の
/// 3 次元（z・軸）と受け継ぎ。決まらない変形の道（view-box でない箱の解けない原点・3 次元の関数と % の組・あふれ・% と組んだ解けない
/// translate、view-box の箱のあふれ）はまだ描かず、恒等の変形の解けない原点は断らない。
#[test]
fn gradients_follow_chrome_review5() {
    let near = |a: [u8; 4], b: [u8; 4]| a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 1);
    type Case = (&'static str, &'static str, (u32, u32), [u8; 4]);
    let cases: [Case; 21] = [
        (
            "fill-box の個別の変形（translate・rotate・scale）",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><linearGradient id="g" gradientUnits="userSpaceOnUse" x2="120" style="transform-box:fill-box;transform-origin:30px 10px;translate:10px 5px;rotate:20deg;scale:1.2"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient><rect width="120" height="60" fill="url(#g)"/></svg>"##,
            (10, 10),
            [231, 23, 0, 255],
        ),
        (
            "fill-box の個別の変形（translate・rotate・scale）",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><linearGradient id="g" gradientUnits="userSpaceOnUse" x2="120" style="transform-box:fill-box;transform-origin:30px 10px;translate:10px 5px;rotate:20deg;scale:1.2"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient><rect width="120" height="60" fill="url(#g)"/></svg>"##,
            (60, 30),
            [40, 214, 0, 255],
        ),
        (
            "fill-box の個別の変形（translate・rotate・scale）",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><linearGradient id="g" gradientUnits="userSpaceOnUse" x2="120" style="transform-box:fill-box;transform-origin:30px 10px;translate:10px 5px;rotate:20deg;scale:1.2"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient><rect width="120" height="60" fill="url(#g)"/></svg>"##,
            (105, 52),
            [0, 119, 136, 255],
        ),
        (
            "fill-box の y 軸の rotate と原点の z",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><linearGradient id="g" gradientUnits="userSpaceOnUse" x2="120" style="transform-box:fill-box;transform-origin:50% 50% 10px;rotate:y 30deg"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient><rect width="120" height="60" fill="url(#g)"/></svg>"##,
            (10, 10),
            [179, 76, 0, 255],
        ),
        (
            "fill-box の y 軸の rotate と原点の z",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><linearGradient id="g" gradientUnits="userSpaceOnUse" x2="120" style="transform-box:fill-box;transform-origin:50% 50% 10px;rotate:y 30deg"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient><rect width="120" height="60" fill="url(#g)"/></svg>"##,
            (60, 30),
            [0, 188, 66, 255],
        ),
        (
            "fill-box の y 軸の rotate と原点の z",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><linearGradient id="g" gradientUnits="userSpaceOnUse" x2="120" style="transform-box:fill-box;transform-origin:50% 50% 10px;rotate:y 30deg"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient><rect width="120" height="60" fill="url(#g)"/></svg>"##,
            (105, 52),
            [0, 0, 255, 255],
        ),
        (
            "fill-box の z の translate と透視",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><linearGradient id="g" gradientUnits="userSpaceOnUse" x2="120" style="transform-box:fill-box;translate:10px 0 20px;transform:perspective(200px) rotateY(20deg)"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient><rect width="120" height="60" fill="url(#g)"/></svg>"##,
            (10, 10),
            [252, 2, 0, 255],
        ),
        (
            "fill-box の z の translate と透視",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><linearGradient id="g" gradientUnits="userSpaceOnUse" x2="120" style="transform-box:fill-box;translate:10px 0 20px;transform:perspective(200px) rotateY(20deg)"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient><rect width="120" height="60" fill="url(#g)"/></svg>"##,
            (60, 30),
            [30, 224, 0, 255],
        ),
        (
            "fill-box の z の translate と透視",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><linearGradient id="g" gradientUnits="userSpaceOnUse" x2="120" style="transform-box:fill-box;translate:10px 0 20px;transform:perspective(200px) rotateY(20deg)"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient><rect width="120" height="60" fill="url(#g)"/></svg>"##,
            (105, 52),
            [0, 86, 169, 255],
        ),
        (
            "fill-box の transform と原点の inherit",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><g style="transform:rotate(20deg) translate(10%,5px);transform-origin:50% 50% 0"><linearGradient id="g" gradientUnits="userSpaceOnUse" x2="120" style="transform-box:fill-box;transform:inherit;transform-origin:inherit"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient></g><rect width="120" height="60" fill="url(#g)"/></svg>"##,
            (10, 10),
            [197, 57, 0, 255],
        ),
        (
            "fill-box の transform と原点の inherit",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><g style="transform:rotate(20deg) translate(10%,5px);transform-origin:50% 50% 0"><linearGradient id="g" gradientUnits="userSpaceOnUse" x2="120" style="transform-box:fill-box;transform:inherit;transform-origin:inherit"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient></g><rect width="120" height="60" fill="url(#g)"/></svg>"##,
            (60, 30),
            [0, 224, 31, 255],
        ),
        (
            "fill-box の transform と原点の inherit",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><g style="transform:rotate(20deg) translate(10%,5px);transform-origin:50% 50% 0"><linearGradient id="g" gradientUnits="userSpaceOnUse" x2="120" style="transform-box:fill-box;transform:inherit;transform-origin:inherit"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient></g><rect width="120" height="60" fill="url(#g)"/></svg>"##,
            (105, 52),
            [0, 13, 243, 255],
        ),
        (
            "fill-box の軸の rotate",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><linearGradient id="g" gradientUnits="userSpaceOnUse" x2="120" style="transform-box:fill-box;transform-origin:30px 30px;rotate:1 1 0 45deg"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient><rect width="120" height="60" fill="url(#g)"/></svg>"##,
            (10, 10),
            [210, 44, 0, 255],
        ),
        (
            "fill-box の軸の rotate",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><linearGradient id="g" gradientUnits="userSpaceOnUse" x2="120" style="transform-box:fill-box;transform-origin:30px 30px;rotate:1 1 0 45deg"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient><rect width="120" height="60" fill="url(#g)"/></svg>"##,
            (60, 30),
            [0, 226, 28, 255],
        ),
        (
            "fill-box の軸の rotate",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><linearGradient id="g" gradientUnits="userSpaceOnUse" x2="120" style="transform-box:fill-box;transform-origin:30px 30px;rotate:1 1 0 45deg"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient><rect width="120" height="60" fill="url(#g)"/></svg>"##,
            (105, 52),
            [0, 15, 240, 255],
        ),
        (
            "fill-box の translate の % は 0",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><linearGradient id="g" gradientUnits="userSpaceOnUse" x2="120" style="transform-box:fill-box;transform-origin:30px 10px;translate:10% 5px;rotate:20deg"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient><rect width="120" height="60" fill="url(#g)"/></svg>"##,
            (10, 10),
            [211, 43, 0, 255],
        ),
        (
            "fill-box の translate の % は 0",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><linearGradient id="g" gradientUnits="userSpaceOnUse" x2="120" style="transform-box:fill-box;transform-origin:30px 10px;translate:10% 5px;rotate:20deg"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient><rect width="120" height="60" fill="url(#g)"/></svg>"##,
            (60, 30),
            [0, 238, 16, 255],
        ),
        (
            "fill-box の translate の % は 0",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><linearGradient id="g" gradientUnits="userSpaceOnUse" x2="120" style="transform-box:fill-box;transform-origin:30px 10px;translate:10% 5px;rotate:20deg"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient><rect width="120" height="60" fill="url(#g)"/></svg>"##,
            (105, 52),
            [0, 27, 229, 255],
        ),
        (
            "fill-box の z の scale と透視",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><linearGradient id="g" gradientUnits="userSpaceOnUse" x2="120" style="transform-box:fill-box;transform-origin:30px 10px;scale:1 1 3;transform:perspective(100px) rotateY(10deg)"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient><rect width="120" height="60" fill="url(#g)"/></svg>"##,
            (10, 10),
            [207, 47, 0, 255],
        ),
        (
            "fill-box の z の scale と透視",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><linearGradient id="g" gradientUnits="userSpaceOnUse" x2="120" style="transform-box:fill-box;transform-origin:30px 10px;scale:1 1 3;transform:perspective(100px) rotateY(10deg)"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient><rect width="120" height="60" fill="url(#g)"/></svg>"##,
            (60, 30),
            [2, 252, 0, 255],
        ),
        (
            "fill-box の z の scale と透視",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><linearGradient id="g" gradientUnits="userSpaceOnUse" x2="120" style="transform-box:fill-box;transform-origin:30px 10px;scale:1 1 3;transform:perspective(100px) rotateY(10deg)"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient><rect width="120" height="60" fill="url(#g)"/></svg>"##,
            (105, 52),
            [0, 73, 182, 255],
        ),
    ];
    for (name, doc, (x, y), want) in cases {
        let got = pixel_at(doc)(x, y);
        assert!(near(got, want), "{name}: {got:?} != {want:?}");
    }
    let g = |style: &str| {
        format!(
            r##"<linearGradient id="g" gradientUnits="userSpaceOnUse" x2="120" style="{style}"><stop offset="0" stop-color="red"/><stop offset="1" stop-color="blue"/></linearGradient><rect width="100" height="60" fill="url(#g) yellow"/>"##
        )
    };
    for style in [
        "transform-box:fill-box;-webkit-transform-origin-x:60px;transform:rotate(30deg)",
        "transform-box:fill-box;transform:translate3d(10%,5px,0) perspective(90px) rotateY(20deg)",
        "transform-box:fill-box;transform-origin:1e300px 0;transform:scale(1e10)",
        "transform-box:fill-box;font-size:20px;translate:1e307em 10%",
        "transform-origin:50% 50%;transform:matrix(1e307,0,0,1,0,0)",
    ] {
        assert_eq!(not_yet(&g(style)), Later::TransformBox, "{style}");
    }
    // 恒等の変形なら、解けない原点は効かない（view-box でない箱も）
    let id = pixel_at(&svg(&g("transform-box:fill-box;-webkit-transform-origin-x:60px;transform:scale(1)")));
    let plain = pixel_at(&svg(&g("")));
    assert_eq!(id(30, 30), plain(30, 30));
}

/// 見積もりが敵対的なグラデーションの文書の実際を下回らない（多くの stop × 多くの参照・長い href の鎖・同じグラデーションを
/// 多くの図形が指す。C3 の 1 回目のレビュー）。
#[test]
fn adversarial_gradient_estimates_hold() {
    let stops: String = (0..300)
        .map(|k| format!(r##"<stop offset="{}" stop-color="#{:06x}"/>"##, f64::from(k) / 300.0, k * 997))
        .collect();
    // 退化の平均：stop を持つ 1 つを 200 のグラデーションが指し、それぞれを図形が使う
    let mut a = format!(r##"<linearGradient id="s" x1=".5" x2=".5" spreadMethod="repeat">{stops}</linearGradient>"##);
    for k in 0..200 {
        a.push_str(&format!(
            r##"<linearGradient id="g{k}" href="#s"/><rect width="5" height="5" fill="url(#g{k})"/>"##
        ));
    }
    build(&svg(&a)).unwrap();
    // 長い href の鎖を、鎖のどこからでも指す
    let mut b = String::new();
    for k in 0..400 {
        b.push_str(&format!(r##"<radialGradient id="c{k}" href="#c{}" r="{}"/>"##, k + 1, 0.1 + f64::from(k) / 1000.0));
    }
    b.push_str(&format!(r##"<radialGradient id="c400">{stops}</radialGradient>"##));
    for k in 0..400 {
        b.push_str(&format!(r##"<circle r="3" fill="url(#c{k})" stroke="url(#c{k})"/>"##));
    }
    build(&svg(&b)).unwrap();
    // 同じグラデーションを多くの図形が指す（描く段まで：形の約束・範囲の一致）
    let mut c = format!(r##"<linearGradient id="g" color-interpolation="linearRGB">{stops}</linearGradient>"##);
    for k in 0..300 {
        c.push_str(&format!(r##"<rect x="{}" width="40" height="40" fill="url(#g)" opacity=".7"/>"##, k % 60));
    }
    let doc = svg(&c);
    build(&doc).unwrap();
    let mut data = vec![0u8, 0, 0, 0];
    data.extend_from_slice(doc.as_bytes());
    assert_eq!(crate::fuzzing::render_ops(&data).check, crate::fuzzing::Check::Ok);
}

/// グラデーションの表の型の大きさが、見積もりの数と同じ（C3）。
#[test]
fn gradient_sizes_match_the_estimate() {
    use crate::doc::weights as w;
    assert_eq!(size_of::<crate::tree::PaintRec>() as u64, w::PAINT_REC_BYTES);
    assert_eq!(size_of::<crate::tree::StopRec>() as u64, w::STOP_REC_BYTES);
    assert_eq!(size_of::<crate::tree::paint::GradRec>() as u64, w::GRAD_REC_BYTES);
    assert_eq!(size_of::<crate::tree::paint::GStop>() as u64, w::GSTOP_BYTES);
    assert_eq!(size_of::<crate::tree::paint::Pending>() as u64, w::PENDING_BYTES);
    assert_eq!(size_of::<crate::tree::MarkerRec>() as u64, w::MARKER_REC_BYTES);
    assert_eq!(size_of::<crate::tree::MarkerUse>() as u64, w::MARKER_USE_BYTES);
    assert_eq!(crate::tree::paint::RESOLVED_SIZE as u64, w::RESOLVED_BYTES);
    assert_eq!(crate::tree::pattern::PAT_REC_SIZE as u64, w::PAT_REC_BYTES);
    assert_eq!(crate::tree::pattern::PAT_RESOLVED_SIZE as u64, w::PAT_RESOLVED_BYTES);
}

/// pattern の行の画素の種類（R・G・B・K（黒）・透明・ほか）。
fn row_kinds(px: &dyn Fn(u32, u32) -> [u8; 4], y: u32) -> String {
    (0..100)
        .map(|x| match px(x, y) {
            [_, _, _, 0] => '.',
            [255, 0, 0, 255] => 'R',
            [0, 255, 0, 255] => 'G',
            [0, 0, 255, 255] => 'B',
            [0, 0, 0, 255] => 'K',
            _ => '?',
        })
        .collect()
}

/// 連長（「数 ＋ 文字」の並び）を開く。
fn unrle(s: &str) -> String {
    let mut out = String::new();
    let mut n = 0usize;
    for c in s.chars() {
        if let Some(d) = c.to_digit(10) {
            n = n * 10 + d as usize;
        } else {
            out.extend(std::iter::repeat_n(c, n));
            n = 0;
        }
    }
    out
}

/// pattern が Chrome と同じに描く（C4 の照らし。scratchpad の c4-probe。y = 50 の行の画素の種類を Chrome の行と比べる）：
/// 置き場所・href の鎖の受け継ぎ（中身・属性・変形・viewBox）・壊れた値・% と em の基準（鎖の頭）・中身の様式・単位・viewBox と
/// preserveAspectRatio・代わりの色の場合・objectBoundingBox の箱・中身の clip・mask の中の pattern・use。
#[test]
fn patterns_follow_chrome() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "base",
            r##"<pattern id="p" patternUnits="userSpaceOnUse" width="50" height="100"><rect width="25" height="100" fill="#ff0000"/></pattern><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "25R25.25R25.",
        ),
        (
            "x-offset",
            r##"<pattern id="p" patternUnits="userSpaceOnUse" width="50" height="100" x="10"><rect width="25" height="100" fill="#ff0000"/></pattern><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "10.25R25.25R15.",
        ),
        (
            "x-pct",
            r##"<pattern id="p" patternUnits="userSpaceOnUse" width="50" height="100" x="10%"><rect width="25" height="100" fill="#ff0000"/></pattern><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "10.25R25.25R15.",
        ),
        (
            "stroke-box",
            r##"<pattern id="p" width=".5" height="1" patternContentUnits="objectBoundingBox"><rect width=".25" height="1" fill="#ff0000"/></pattern><rect x="20" y="20" width="60" height="60" fill="none" stroke="url(#p) #00ff00" stroke-width="40"/>"##,
            "5R15.15R25.5R15.15R5.",
        ),
        (
            "inherit-fill",
            r##"<pattern id="p" patternUnits="userSpaceOnUse" width="50" height="100" fill="#0000ff"><rect width="25" height="100"/></pattern><g fill="#ffff00"><rect width="100" height="100" fill="url(#p) #00ff00"/></g>"##,
            "25B25.25B25.",
        ),
        (
            "inherit-from-ref",
            r##"<pattern id="p" patternUnits="userSpaceOnUse" width="50" height="100" ><rect width="25" height="100"/></pattern><g fill="#0000ff" color="#ffff00"><rect width="100" height="100" fill="url(#p) #00ff00"/></g>"##,
            "25K25.25K25.",
        ),
        (
            "href-attrs",
            r##"<pattern id="b" patternUnits="userSpaceOnUse" width="20" height="100" x="5"><rect width="5" height="100" fill="#ff0000"/></pattern><pattern id="p" xlink:href="#b"/><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "5.5R15.5R15.5R15.5R15.5R10.",
        ),
        (
            "href-own-children",
            r##"<pattern id="b" patternUnits="userSpaceOnUse" width="20" height="100"><rect width="5" height="100" fill="#ff0000"/></pattern><pattern id="p" href="#b"><rect width="10" height="100" fill="#0000ff"/></pattern><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "10B10.10B10.10B10.10B10.10B10.",
        ),
        (
            "href-override-w",
            r##"<pattern id="b" patternUnits="userSpaceOnUse" width="20" height="100"><rect width="5" height="100" fill="#ff0000"/></pattern><pattern id="p" href="#b" width="40"/><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "5R35.5R35.5R15.",
        ),
        (
            "href-children-style",
            r##"<pattern id="b" patternUnits="userSpaceOnUse" width="20" height="100" fill="#0000ff"><rect width="5" height="100"/></pattern><pattern id="p" href="#b" fill="#ffff00"/><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "5B15.5B15.5B15.5B15.5B15.",
        ),
        (
            "href-transform",
            r##"<pattern id="b" patternTransform="translate(25 0)" patternUnits="userSpaceOnUse" width="50" height="100"><rect width="25" height="100" fill="#ff0000"/></pattern><pattern id="p" href="#b"/><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "25.25R25.25R",
        ),
        (
            "href-vb",
            r##"<pattern id="b" viewBox="0 0 1 1" preserveAspectRatio="none"><rect width=".5" height="1" fill="#ff0000"/></pattern><pattern id="p" href="#b" patternUnits="userSpaceOnUse" width="50" height="100"/><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "25R25.25R25.",
        ),
        (
            "href-grad",
            r##"<linearGradient id="b"><stop stop-color="#0000ff"/></linearGradient><pattern id="p" href="#b" patternUnits="userSpaceOnUse" width="50" height="100"><rect width="25" height="100" fill="#ff0000"/></pattern><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "25R25.25R25.",
        ),
        (
            "obb-content-vb",
            r##"<pattern id="p" width=".5" height="1" patternContentUnits="objectBoundingBox" viewBox="0 0 50 100"><rect width="25" height="100" fill="#ff0000"/></pattern><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "25R25.25R25.",
        ),
        (
            "obb-units-pct",
            r##"<pattern id="p" width="50%" height="100%"><rect width="25" height="100" fill="#ff0000"/></pattern><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "25R25.25R25.",
        ),
        (
            "content-clip",
            r##"<pattern id="p" patternUnits="userSpaceOnUse" width="50" height="100" ><clipPath id="c"><rect width="10" height="100"/></clipPath><rect width="25" height="100" fill="#ff0000" clip-path="url(#c)"/></pattern><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "10R40.10R40.",
        ),
        (
            "content-pct",
            r##"<pattern id="p" patternUnits="userSpaceOnUse" width="50" height="100" ><rect width="25%" height="100" fill="#ff0000"/></pattern><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "25R25.25R25.",
        ),
        (
            "content-pct-vb",
            r##"<pattern id="p" patternUnits="userSpaceOnUse" width="50" height="100" viewBox="0 0 10 100" preserveAspectRatio="none"><rect width="50%" height="100" fill="#ff0000"/></pattern><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "100R",
        ),
        (
            "content-switch",
            r##"<pattern id="p" patternUnits="userSpaceOnUse" width="50" height="100" ><switch><rect systemLanguage="xx" width="25" height="100" fill="#0000ff"/><rect width="25" height="100" fill="#ff0000"/></switch></pattern><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "25R25.25R25.",
        ),
        (
            "child-dn",
            r##"<pattern id="p" patternUnits="userSpaceOnUse" width="50" height="100" ><rect width="25" height="100" fill="#ff0000" style="display:none"/><rect x="25" width="5" height="100" fill="#0000ff"/></pattern><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "25.5B45.5B20.",
        ),
        (
            "vis-hidden-pat",
            r##"<pattern id="p" patternUnits="userSpaceOnUse" width="50" height="100" visibility="hidden"><rect width="25" height="100" fill="#ff0000"/></pattern><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "100.",
        ),
        (
            "vis-child-visible",
            r##"<pattern id="p" patternUnits="userSpaceOnUse" width="50" height="100" visibility="hidden"><rect width="25" height="100" fill="#ff0000" visibility="visible"/></pattern><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "25R25.25R25.",
        ),
        (
            "cv-hidden",
            r##"<pattern id="p" patternUnits="userSpaceOnUse" width="50" height="100" style="content-visibility:hidden"><rect width="25" height="100" fill="#ff0000"/></pattern><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "100.",
        ),
        (
            "w-zero",
            r##"<pattern id="p" patternUnits="userSpaceOnUse" width="0" height="100" ><rect width="25" height="100" fill="#ff0000"/></pattern><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "100G",
        ),
        (
            "w-neg",
            r##"<pattern id="p" patternUnits="userSpaceOnUse" width="-50" height="100" ><rect width="25" height="100" fill="#ff0000"/></pattern><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "100G",
        ),
        (
            "vb-zero",
            r##"<pattern id="p" patternUnits="userSpaceOnUse" width="50" height="100" viewBox="0 0 0 10"><rect width="25" height="100" fill="#ff0000"/></pattern><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "100G",
        ),
        (
            "vb-neg",
            r##"<pattern id="p" patternUnits="userSpaceOnUse" width="50" height="100" viewBox="0 0 -10 10"><rect width="25" height="100" fill="#ff0000"/></pattern><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "25R25.25R25.",
        ),
        (
            "pt-singular",
            r##"<pattern id="p" patternUnits="userSpaceOnUse" width="50" height="100" patternTransform="scale(0 1)"><rect width="25" height="100" fill="#ff0000"/></pattern><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "100G",
        ),
        (
            "no-children",
            r##"<pattern id="p" patternUnits="userSpaceOnUse" width="50" height="100"/><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "100G",
        ),
        (
            "only-dn-children",
            r##"<pattern id="p" patternUnits="userSpaceOnUse" width="50" height="100"><rect width="25" height="100" fill="#ff0000" style="display:none"/></pattern><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "100.",
        ),
        (
            "dn-g",
            r##"<g style="display:none"><pattern id="p" patternUnits="userSpaceOnUse" width="50" height="100"><rect width="25" height="100" fill="#ff0000"/></pattern></g><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "25R25.25R25.",
        ),
        (
            "dn-self",
            r##"<pattern id="p" patternUnits="userSpaceOnUse" width="50" height="100" style="display:none"><rect width="25" height="100" fill="#ff0000"/></pattern><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "100G",
        ),
        (
            "in-clip",
            r##"<clipPath id="c"><pattern id="p" patternUnits="userSpaceOnUse" width="50" height="100"><rect width="25" height="100" fill="#ff0000"/></pattern></clipPath><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "25R25.25R25.",
        ),
        (
            "in-mask",
            r##"<mask id="m"><pattern id="p" patternUnits="userSpaceOnUse" width="50" height="100"><rect width="25" height="100" fill="#ff0000"/></pattern></mask><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "25R25.25R25.",
        ),
        (
            "in-symbol",
            r##"<symbol><pattern id="p" patternUnits="userSpaceOnUse" width="50" height="100"><rect width="25" height="100" fill="#ff0000"/></pattern></symbol><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "25R25.25R25.",
        ),
        (
            "in-marker",
            r##"<marker id="mk"><pattern id="p" patternUnits="userSpaceOnUse" width="50" height="100"><rect width="25" height="100" fill="#ff0000"/></pattern></marker><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "25R25.25R25.",
        ),
        (
            "in-grad",
            r##"<linearGradient id="o"><pattern id="p" patternUnits="userSpaceOnUse" width="50" height="100"><rect width="25" height="100" fill="#ff0000"/></pattern></linearGradient><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "25R25.25R25.",
        ),
        (
            "in-a",
            r##"<a><pattern id="p" patternUnits="userSpaceOnUse" width="50" height="100"><rect width="25" height="100" fill="#ff0000"/></pattern></a><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "25R25.25R25.",
        ),
        (
            "in-defs-dn",
            r##"<defs style="display:none"><pattern id="p" patternUnits="userSpaceOnUse" width="50" height="100"><rect width="25" height="100" fill="#ff0000"/></pattern></defs><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "100G",
        ),
        (
            "in-switch-false",
            r##"<switch><g systemLanguage="xx"><pattern id="p" patternUnits="userSpaceOnUse" width="50" height="100"><rect width="25" height="100" fill="#ff0000"/></pattern></g><g/></switch><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "100G",
        ),
        (
            "in-unknown",
            r##"<foo><pattern id="p" patternUnits="userSpaceOnUse" width="50" height="100"><rect width="25" height="100" fill="#ff0000"/></pattern></foo><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "100G",
        ),
        (
            "in-rect",
            r##"<rect width="0" height="0"><pattern id="p" patternUnits="userSpaceOnUse" width="50" height="100"><rect width="25" height="100" fill="#ff0000"/></pattern></rect><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "100G",
        ),
        (
            "bad-w",
            r##"<pattern id="b" patternUnits="userSpaceOnUse" width="50" height="100"><rect width="25" height="100" fill="#ff0000"/></pattern><pattern id="p" href="#b" width="foo"/><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "100G",
        ),
        (
            "bad-x",
            r##"<pattern id="b" patternUnits="userSpaceOnUse" x="10" width="50" height="100"><rect width="25" height="100" fill="#ff0000"/></pattern><pattern id="p" href="#b" x="foo"/><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "25R25.25R25.",
        ),
        (
            "bad-units",
            r##"<pattern id="b" patternUnits="userSpaceOnUse" width="50" height="100"><rect width="25" height="100" fill="#ff0000"/></pattern><pattern id="p" href="#b" patternUnits="foo"/><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "2?20R7?71.",
        ),
        (
            "em-chain",
            r##"<pattern id="b" patternUnits="userSpaceOnUse" width="5em" height="100" style="font-size:10px"><rect width="25" height="100" fill="#ff0000"/></pattern><g font-size="20"><pattern id="p" href="#b"/></g><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "25R75.",
        ),
        (
            "em-w",
            r##"<pattern id="p" patternUnits="userSpaceOnUse" width="5em" height="100" style="font-size:10px"><rect width="25" height="100" fill="#ff0000"/></pattern><rect width="100" height="100" fill="url(#p) #00ff00" style="font-size:20px"/>"##,
            "25R25.25R25.",
        ),
        (
            "pct-w",
            r##"<pattern id="p" patternUnits="userSpaceOnUse" width="50%" height="100" ><rect width="25" height="100" fill="#ff0000"/></pattern><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "25R25.25R25.",
        ),
        (
            "bad-vb",
            r##"<pattern id="b" patternUnits="userSpaceOnUse" width="50" viewBox="0 0 10 100" preserveAspectRatio="none" height="100"><rect width="25" height="100" fill="#ff0000"/></pattern><pattern id="p" href="#b" viewBox="foo"/><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "100R",
        ),
        (
            "cunits-bad",
            r##"<pattern id="b" patternUnits="userSpaceOnUse" width="50" height="100" patternContentUnits="objectBoundingBox"><rect width=".25" height="1" fill="#ff0000"/></pattern><pattern id="p" href="#b" patternContentUnits="foo"/><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "100.",
        ),
        (
            "pt-css",
            r##"<pattern id="p" patternUnits="userSpaceOnUse" width="50" height="100" style="transform:translate(25px,0)" patternTransform="translate(10 0)"><rect width="25" height="100" fill="#ff0000"/></pattern><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "25.25R25.25R",
        ),
        (
            "pt-none",
            r##"<pattern id="b" patternUnits="userSpaceOnUse" width="50" height="100" patternTransform="translate(25 0)"><rect width="25" height="100" fill="#ff0000"/></pattern><pattern id="p" href="#b" style="transform:none"/><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "25.25R25.25R",
        ),
        (
            "pat-css-transform",
            r##"<pattern id="p" patternUnits="userSpaceOnUse" width="50" height="100" style="transform:translate(25px,0)"><rect width="25" height="100" fill="#ff0000"/></pattern><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "25.25R25.25R",
        ),
        (
            "pat-css-and-attr",
            r##"<pattern id="p" patternUnits="userSpaceOnUse" width="50" height="100" patternTransform="translate(25 0)" style="transform:none"><rect width="25" height="100" fill="#ff0000"/></pattern><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "25R25.25R25.",
        ),
        (
            "pat-transform-attr",
            r##"<pattern id="p" patternUnits="userSpaceOnUse" width="50" height="100" transform="translate(25 0)"><rect width="25" height="100" fill="#ff0000"/></pattern><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "25R25.25R25.",
        ),
        (
            "pat-opacity",
            r##"<pattern id="p" patternUnits="userSpaceOnUse" width="50" height="100" opacity="0.5"><rect width="25" height="100" fill="#ff0000"/></pattern><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "25R25.25R25.",
        ),
        (
            "vb-x",
            r##"<pattern id="p" patternUnits="userSpaceOnUse" x="10" width="50" height="100" viewBox="5 0 10 100" preserveAspectRatio="none"><rect x="5" width="5" height="100" fill="#ff0000"/></pattern><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "10.25R25.25R15.",
        ),
        (
            "vb-meet",
            r##"<pattern id="p" patternUnits="userSpaceOnUse" width="50" height="100" viewBox="0 0 10 10"><rect x="-100" y="-100" width="200" height="200" fill="#0000ff"/><rect width="10" height="10" fill="#ff0000"/></pattern><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "100R",
        ),
        (
            "vb-slice",
            r##"<pattern id="p" patternUnits="userSpaceOnUse" width="50" height="100" viewBox="0 0 10 10" preserveAspectRatio="xMinYMin slice"><rect width="5" height="10" fill="#ff0000"/></pattern><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "100R",
        ),
        (
            "overflow-vis",
            r##"<pattern id="p" patternUnits="userSpaceOnUse" width="50" height="100" overflow="visible"><rect x="-10" width="25" height="100" fill="#ff0000"/></pattern><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "15R35.15R35.",
        ),
        (
            "mask-content",
            r##"<mask id="m"><rect width="100" height="100" fill="url(#p)"/></mask><pattern id="p" patternUnits="userSpaceOnUse" width="50" height="100"><rect width="25" height="100" fill="#ffffff"/></pattern><rect width="100" height="100" fill="#ff0000" mask="url(#m)"/>"##,
            "25R25.25R25.",
        ),
        (
            "clip-content",
            r##"<clipPath id="c"><rect width="100" height="100" fill="url(#p)"/></clipPath><pattern id="p" patternUnits="userSpaceOnUse" width="50" height="100"><rect width="25" height="100" fill="#ffffff"/></pattern><rect width="100" height="100" fill="#ff0000" clip-path="url(#c)"/>"##,
            "100R",
        ),
        (
            "href-children-text",
            r##"<pattern id="b"><rect width="25" height="100" fill="#0000ff"/></pattern><pattern id="p" href="#b" patternUnits="userSpaceOnUse" width="50" height="100"> </pattern><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "25B25.25B25.",
        ),
        (
            "href-children-desc",
            r##"<pattern id="b"><rect width="25" height="100" fill="#0000ff"/></pattern><pattern id="p" href="#b" patternUnits="userSpaceOnUse" width="50" height="100"><desc>x</desc></pattern><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "100.",
        ),
        (
            "href-children-unknown",
            r##"<pattern id="b"><rect width="25" height="100" fill="#0000ff"/></pattern><pattern id="p" href="#b" patternUnits="userSpaceOnUse" width="50" height="100"><foo/></pattern><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "100.",
        ),
        (
            "href-dn-pat",
            r##"<pattern id="b" style="display:none"><rect width="25" height="100" fill="#0000ff"/></pattern><pattern id="p" href="#b" patternUnits="userSpaceOnUse" width="50" height="100"/><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "100G",
        ),
        (
            "obb-zero-line",
            r##"<pattern id="p" width=".5" height=".5"><rect width="1" height="1" fill="#ff0000"/></pattern><line x1="10" y1="50" x2="90" y2="50" stroke="url(#p) #00ff00" stroke-width="20"/>"##,
            "10.80G10.",
        ),
        (
            "obb-zero-line-nofb",
            r##"<pattern id="p" width=".5" height=".5"><rect width="1" height="1" fill="#ff0000"/></pattern><line x1="10" y1="50" x2="90" y2="50" stroke="url(#p)" stroke-width="20"/>"##,
            "100.",
        ),
        (
            "obb-zero-user",
            r##"<pattern id="p" patternUnits="userSpaceOnUse" width="50" height="50"><rect width="25" height="100" fill="#ff0000"/></pattern><line x1="10" y1="50" x2="90" y2="50" stroke="url(#p) #00ff00" stroke-width="20"/>"##,
            "10.15R25.25R25.",
        ),
        (
            "obb-zero-content",
            r##"<pattern id="p" patternUnits="userSpaceOnUse" width="50" height="50" patternContentUnits="objectBoundingBox"><rect width="1" height="1" fill="#ff0000"/></pattern><line x1="10" y1="50" x2="90" y2="50" stroke="url(#p) #00ff00" stroke-width="20"/>"##,
            "100.",
        ),
        (
            "use-ref",
            r##"<pattern id="p" patternUnits="userSpaceOnUse" width="50" height="100"><rect width="25" height="100" fill="#ff0000"/></pattern><defs><rect id="r" width="100" height="100" fill="url(#p)"/></defs><use href="#r" x="10"/>"##,
            "10.25R25.25R15.",
        ),
        (
            "in-use-shadow",
            r##"<defs><g id="g"><pattern id="p" patternUnits="userSpaceOnUse" width="50" height="100"><rect width="25" height="100" fill="#ff0000"/></pattern></g></defs><use href="#g"/><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "25R25.25R25.",
        ),
        (
            "content-use-out",
            r##"<rect id="u" width="25" height="100" fill="#ff0000" style="display:none"/><g id="v"><rect width="25" height="100" fill="#0000ff"/></g><pattern id="p" patternUnits="userSpaceOnUse" width="50" height="100"><use href="#v"/></pattern><rect width="100" height="100" fill="url(#p) #00ff00"/>"##,
            "25B25.25B25.",
        ),
        (
            "stroke-pattern",
            r##"<pattern id="p" patternUnits="userSpaceOnUse" width="50" height="100"><rect width="25" height="100" fill="#ff0000"/></pattern><line x1="0" y1="50" x2="100" y2="50" stroke="url(#p)" stroke-width="20"/>"##,
            "25R25.25R25.",
        ),
    ];
    for (name, body, want) in cases {
        let got = row_kinds(&pixel_at(&svg(body)), 50);
        assert_eq!(got, unrle(want), "{name}");
    }
}

/// 塗る中身のない use の pattern の塗りと、marker を付ける要素のない use の marker：数えが届いた要素の参照先は型紙として
/// 中身を 1 度作るので、展開の数えは倍率が 0 でも 1 倍を足す（見積もり ≥ 実際。M3 の長いファズの tree・render が見つけた。
/// ADR-194 (1)）。
#[test]
fn templates_without_users_fit_the_estimate() {
    let pat = r##"<pattern id="p" patternUnits="userSpaceOnUse" width="20" height="20"><rect x="10" y="10" width="10" height="10" fill="green"/></pattern>"##;
    let mk = r##"<marker id="m" markerWidth="9" markerHeight="9"><rect width="5" height="5"/><circle r="3"/><ellipse rx="2" ry="1"/></marker>"##;
    let docs = [
        format!(r##"{pat}<use fill="url(#p)"/>"##),
        format!(r##"{pat}<use stroke="url(#p)"/>"##),
        format!(r##"{pat}<use href="#nothere" fill="url(#p)"/>"##),
        format!(r##"{pat}<g id="e"/><use href="#e" fill="url(#p)"/>"##),
        // href の鎖は型紙の印の付け方の確かめ（`template_paints` が鎖の両方の塗る要素を足すゆとりで、直しを外しても下回りは
        // 見えない。ほかの形は直しを外すと落ちる。1 回目のレビューの軽微 1。ADR-195 (2)）
        format!(r##"{pat}<pattern id="q" href="#p"/><use fill="url(#q)"/>"##),
        // 本当の輪の use（中身を数えない枝）と、受け継いだ塗りの use（長いファズの直しの 2 回目のレビューの軽微 4。ADR-196 (4)）
        format!(r##"{pat}<g id="g"><use href="#g" fill="url(#p)"/></g>"##),
        format!(r##"{pat}<g fill="url(#p)"><use/></g>"##),
        format!(r##"{mk}<use marker-start="url(#m)"/>"##),
        format!(r##"{mk}<g id="e"/><use href="#e" marker-end="url(#m)"/>"##),
    ];
    for doc in &docs {
        let t = build(&svg(doc)).unwrap();
        // 型紙の中身を作っている（数えの漏れが出る形になっている）
        assert!(!t.templates.as_slice().is_empty(), "{doc}");
        let mut data = vec![0u8, 0, 0, 0];
        data.extend_from_slice(svg(doc).as_bytes());
        assert_eq!(crate::fuzzing::render_ops(&data).check, crate::fuzzing::Check::Ok, "{doc}");
    }
}

/// 輪として取り除いた clip-path・mask・marker の参照は木を作る段が使わないので、展開の数えの 2 度目でも足さない：規則で全部の
/// 要素に付け、型紙の中身が use で木の全体を指す文書の見積もりが、要素の数の 2 乗にふくらまない（前は要素 300 の marker の形で
/// 手間 3.5 億・山 286 MB、実際の手間 23 万。長いファズの直しの 1 回目の中 1・2 回目の中 1。ADR-195 (1)・ADR-196 (1)）。
#[test]
fn removed_cycles_do_not_inflate_the_estimate() {
    let rects: String = (0..300).map(|i| format!(r#"<rect x="{}" y="1" width="1" height="1"/>"#, i % 90)).collect();
    let docs = [
        format!(
            r##"<defs><clipPath id="c"><use href="#i0"/></clipPath></defs><style>* {{ clip-path: url(#c) }}</style><g id="i0">{rects}</g>"##
        ),
        format!(
            r##"<defs><mask id="k"><use href="#i0"/></mask></defs><style>g, rect {{ mask: url(#k) }}</style><g id="i0">{rects}</g>"##
        ),
        format!(
            r##"<defs><marker id="m" markerWidth="5" markerHeight="5"><use href="#i0"/></marker></defs><style>* {{ marker-start: url(#m) }}</style><g id="i0">{rects}</g>"##
        ),
    ];
    for doc in &docs {
        let src = svg(doc);
        let d = crate::doc::parse(src.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
        let e = d.estimate_build(&crate::Resources::NONE, &Never).unwrap();
        assert!(e.work < 50_000_000 && e.peak_bytes < 64 << 20, "{e:?}: {doc}");
        build(&src).unwrap();
    }
}

/// pattern のまだ描かない形と、敵対的な文書の見積もり ≥ 実際・範囲の描画 ＝ 全体の切り出し（`fuzzing::render_ops`。C4）。
#[test]
fn pattern_refusals_and_estimates() {
    // href の鎖の輪・中身から自分を参照・中身の非スケーリングの線・文脈の塗りの pattern はまだ描かない
    let cycle = r##"<pattern id="b" href="#p" patternUnits="userSpaceOnUse" width="50" height="100"><rect width="25" height="100" fill="red"/></pattern><pattern id="p" href="#b"/><rect width="100" height="100" fill="url(#p)"/>"##;
    assert_eq!(not_yet(cycle), Later::Pattern);
    let selfref = r##"<pattern id="p" patternUnits="userSpaceOnUse" width="50" height="100"><rect width="25" height="100" fill="url(#p) blue"/></pattern><rect width="100" height="100" fill="url(#p)"/>"##;
    assert_eq!(not_yet(selfref), Later::Pattern);
    let ns = r##"<pattern id="p" patternUnits="userSpaceOnUse" width="50" height="100"><line x2="50" y2="50" stroke="red" vector-effect="non-scaling-stroke"/></pattern><rect width="100" height="100" fill="url(#p)"/>"##;
    assert_eq!(not_yet(ns), Later::Pattern);
    let ctx = r##"<defs><pattern id="p" patternUnits="userSpaceOnUse" width="10" height="10"><rect width="5" height="5"/></pattern><rect id="r" width="10" height="10" fill="context-fill"/></defs><use href="#r" fill="url(#p)"/>"##;
    assert_eq!(not_yet(ctx), Later::Pattern);
    let run = |doc: &str| {
        let mut data = vec![0u8, 0, 0, 0];
        data.extend_from_slice(doc.as_bytes());
        let o = crate::fuzzing::render_ops(&data);
        assert_eq!(o.check, crate::fuzzing::Check::Ok, "{doc}");
        o.reached
    };
    let check = |doc: &str| assert!(run(doc), "描く段まで届かない：{doc}");
    // 同じ pattern を多くの図形が指す（タイルを共有する）
    let mut many = String::from(
        r##"<pattern id="p" patternUnits="userSpaceOnUse" width="7" height="7" patternTransform="rotate(30)"><circle cx="3" cy="3" r="2.5" fill="#08f"/></pattern>"##,
    );
    for k in 0..400 {
        many.push_str(&format!(
            r##"<rect x="{}" y="{}" width="9" height="9" fill="url(#p)"/>"##,
            (k * 7) % 90,
            (k * 13) % 90
        ));
    }
    check(&svg(&many));
    // objectBoundingBox の入れ子：同じ大きさの参照は鍵が同じ（段ごとに 1 枚）、違う大きさは段ごとに倍になる
    for same in [true, false] {
        let mut nest = String::new();
        // 展開の数は参照ごとに倍になる（木を作る段の重み）ので、ファズの上限の内に収まる段の数で
        let levels = if same { 8 } else { 6 };
        for k in 0..levels {
            let w2 = if same { 0.5 } else { 0.3 };
            nest.push_str(&format!(
                r##"<pattern id="p{k}" width=".5" height=".5" patternContentUnits="objectBoundingBox"><rect width=".5" height=".5" fill="url(#p{n}) #f00"/><rect x=".5" y=".5" width="{w2}" height=".5" fill="url(#p{n}) #00f"/></pattern>"##,
                n = k + 1
            ));
        }
        nest.push_str(&format!(
            r##"<pattern id="p{levels}" width="1" height="1"><rect width="1" height="1" fill="#0a0"/></pattern>"##
        ));
        nest.push_str(r##"<rect width="100" height="100" fill="url(#p0)"/>"##);
        check(&svg(&nest));
    }
    // 巨大なタイル（objectBoundingBox の pattern を大きな楕円に）：格子は 2048² に縮め、タイルの画素は窓に抑える
    // （楕円の縁がキャンバスの外にあるので、キャンバスを覆う矩形で塗る：中身の円は格子いっぱい）
    let huge = r##"<pattern id="p" width="1" height="1" patternContentUnits="objectBoundingBox"><circle cx=".5" cy=".5" r=".5" fill="#f80"/></pattern><rect x="-46616" y="-46616" width="93333" height="93333" fill="url(#p)"/>"##;
    // （見積もりはタイルの中身を描く手間を格子の全体で数えるので、ファズの上限では断りうる：断っても同じに断る）
    run(&svg(huge));
    let t = build(&svg(huge)).unwrap();
    let plan = t.plan(&crate::plan::RenderOptions::DEFAULT, &Never).unwrap();
    assert!(plan.held_bytes() < 1 << 20, "{}", plan.held_bytes());
    // タイルの中の群・mask・clip と、範囲の境をまたぐタイル
    let inner = r##"<mask id="m"><rect width="20" height="20" fill="#fff" fill-opacity=".5"/></mask><clipPath id="c"><circle cx="10" cy="10" r="8"/></clipPath><pattern id="p" patternUnits="userSpaceOnUse" width="20" height="20" patternTransform="rotate(15) scale(1.3)"><g opacity=".7"><rect width="12" height="12" fill="#f00"/><rect x="6" y="6" width="12" height="12" fill="#00f"/></g><rect width="20" height="20" fill="#0f0" mask="url(#m)" clip-path="url(#c)"/></pattern><rect x="3" y="7" width="90" height="80" fill="url(#p)" stroke="url(#p)" stroke-width="6"/>"##;
    check(&svg(inner));
}

/// C4 の 1 回目のレビューの再現の文書（scratchpad の review-c4-1/repro）。
const R1: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200"> <defs> <pattern id="P" patternUnits="userSpaceOnUse" width="1000" height="1000"> <rect width="500" height="500" fill="red"/> </pattern> </defs> <rect x="-10.5" y="10" width="10.3" height="10" fill="url(#P)"/> </svg>"##;
const R2: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="300" height="300"> <defs><pattern id="P" patternUnits="userSpaceOnUse" width="300" height="300"><rect width="150" height="150" fill="red"/></pattern> <pattern id="Q" patternUnits="userSpaceOnUse" width="300" height="300"><rect width="300" height="300" fill="url(#P)"/></pattern></defs> <rect width="3" height="3" fill="url(#P)"/><rect x="10" y="10" width="3" height="3" fill="url(#Q)"/></svg>"##;
const R3: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="60" height="40"><defs><clipPath id="c"><circle cx="30" cy="30" r="25"/></clipPath><mask id="m"><rect width="60" height="60" fill="#888"/></mask><pattern id="p0" width="0.11" height="0.88" x="27.75" y="-23.13"><rect x="10.18" y="18.31" width="45.24" height="19.00" fill="url(#p1)" stroke="none" stroke-width="5.63" transform="matrix(-1.65 -0.50 0.91 0.83 36.38 -8.63)" fill-opacity="0.55"/><path d="M54.08 31.58 L43.20 9.87 Q50.64 24.87 39.69 18.22 Z" fill="url(#p1) #0f0" stroke="none" stroke-width="2.23" transform="translate(35.42 16.86) skewX(-5.93)"/></pattern><pattern id="p1" patternUnits="userSpaceOnUse" width="10.44" height="47.15" patternContentUnits="objectBoundingBox" patternTransform="rotate(80.75) scale(2.91 2.00)"></pattern><pattern id="p2" width="0.84" height="0.51" x="-13.78" y="3.33"><rect x="0.65" y="22.76" width="68.84" height="52.03" fill="#0a0" stroke="none" stroke-width="5.67" transform="translate(-20.93 -22.50) skewX(-9.83)" opacity="0.39"/><rect x="32.87" y="36.83" width="33.88" height="18.76" fill="#0a0" stroke="#00f" stroke-width="2.60" transform="scale(1.11 0.29)"/><circle cx="42.40" cy="63.86" r="11.86" fill="none" stroke="none" stroke-width="6.68" /></pattern></defs><ellipse cx="29.90" cy="15.08" rx="39.64" ry="6.29" fill="url(#p0)" stroke="none" stroke-width="1.18" /></svg>"##;
const R4: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="120"> <defs> <mask id="m" maskUnits="userSpaceOnUse" x="0" y="0" width="40" height="40"> <rect x="5" y="5" width="30" height="30" fill="none" stroke="white" stroke-width="2" vector-effect="non-scaling-stroke"/> </mask> <pattern id="p" patternUnits="userSpaceOnUse" width="40" height="40" patternTransform="scale(3)"> <rect width="40" height="40" fill="blue" mask="url(#m)"/> </pattern> </defs> <rect width="120" height="120" fill="url(#p)"/> </svg>"##;
const R5: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"> <defs> <pattern id="p" patternUnits="userSpaceOnUse" width="20" height="20" patternTransform="rotate(30)" style="transform-origin: 50% 50%; transform-box: fill-box"><rect width="10" height="20" fill="#f00"/></pattern> </defs> <rect x="10" y="10" width="80" height="80" fill="url(#p) #0f0"/> </svg>"##;
const R6: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"> <defs> <pattern id="p" width="1" height="1"><rect x="-500" y="-500" width="1000" height="1000" fill="red"/></pattern> </defs> <path d="M10 50 L90 50.0000001" stroke="url(#p) green" stroke-width="10"/> <path d="M10 20 L90 20" stroke="url(#p) blue" stroke-width="10"/> <path d="M10 80 L90 80.001" stroke="url(#p) blue" stroke-width="10"/> </svg>"##;
const R7: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"> <defs> <pattern id="p" patternUnits="userSpaceOnUse" width="20" height="20"><g clip-path="url(#c)"><rect width="10" height="20" fill="#f00"/></g> <clipPath id="c"><rect width="5" height="5"/><rect y="10" width="5" height="5" fill="url(#p)"/></clipPath></pattern> </defs> <rect x="0" y="0" width="100" height="100" fill="url(#p)"/> </svg>"##;

/// C4 の 1 回目のレビューの照らし（ADR-149）：キャンバスの外の項目の空の窓・あとの参照で全体になる窓・タイルの中身の辺の最大
/// （倍率の頭 8 通りの描く段まで：見積もり ≥ 実際）、中身から使う mask の非スケーリングの線と view-box でない箱の変形はまだ描かない、
/// objectBoundingBox の f32 の空の箱は代わりの色、clipPath の子の塗りはありもしない輪を作らない（値は Chrome の乗算済みの画素）。
#[test]
fn patterns_follow_review1() {
    for doc in [R1, R2, R3] {
        for head in 0u8..8 {
            let mut data = vec![head, 0, 0, 0];
            data.extend_from_slice(doc.as_bytes());
            assert_eq!(crate::fuzzing::render_ops(&data).check, crate::fuzzing::Check::Ok, "{head} {doc}");
        }
    }
    let nyet = |doc: &str| match build(doc) {
        Err(Error::Unsupported(u)) => match u.feature {
            Feature::NotYet(l) => l,
            f => panic!("{f:?}"),
        },
        r => panic!("{:?}", r.map(|t| t.nodes.len())),
    };
    assert_eq!(nyet(R4), Later::Pattern);
    assert_eq!(nyet(R5), Later::TransformBox);
    assert_eq!(pixel_at(R6)(50, 50), [0, 128, 0, 255]);
    assert_eq!(pixel_at(R7)(7, 2), [0, 0, 0, 0]);
    assert_eq!(pixel_at(R7)(2, 2), [255, 0, 0, 255]);
}

const S1: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="120"><defs><pattern id="b" width="40" height="40" patternUnits="userSpaceOnUse"><rect width="20" height="20" fill="red"/><rect x="20" y="20" width="20" height="20" fill="blue"/><rect x="20" width="20" height="20" fill="lime"/><rect y="20" width="20" height="20" fill="yellow"/></pattern><pattern id="p1" href="#b"/><pattern id="p2" href="#b" x="17" y="11"/></defs><rect x="30" y="30" width="15" height="15" fill="url(#p1)" stroke="url(#p2)" stroke-width="2"/></svg>"##;
const S2: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="60" height="40"><pattern id="b" patternUnits="userSpaceOnUse" width="40" height="40"><rect width="20" height="20" fill="red"/><rect x="20" y="20" width="20" height="20" fill="blue"/></pattern><pattern id="p" href="#b" patternTransform="translate(9 5)"/><rect x="10" y="10" width="20" height="15" fill="url(#p)" stroke="url(#b)" stroke-width="3"/></svg>"##;
const NSU1: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="60" height="40"><pattern id="base" patternUnits="userSpaceOnUse" width="10" height="10"><rect width="5" height="5" fill="none" stroke="black" vector-effect="non-scaling-stroke"/></pattern><pattern id="p" href="#base"><rect width="5" height="5" fill="red"/></pattern><rect x="0" y="0" width="60" height="40" fill="url(#p)"/></svg>"##;
const NSU2: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="60" height="40"><pattern id="p" patternUnits="userSpaceOnUse" width="0" height="10"><rect width="5" height="5" fill="none" stroke="black" vector-effect="non-scaling-stroke"/></pattern><rect x="0" y="0" width="60" height="40" fill="url(#p) green"/></svg>"##;
const NSU3: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="60" height="40"><pattern id="base" patternUnits="userSpaceOnUse" width="10" height="10"><rect width="5" height="5" fill="url(#base) blue"/></pattern><pattern id="p" href="#base"><rect width="5" height="5" fill="red"/></pattern><rect x="0" y="0" width="60" height="40" fill="url(#p)"/></svg>"##;
const NSU4: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="60" height="40"><pattern id="base" patternUnits="userSpaceOnUse" width="10" height="10"><rect width="5" height="5" fill="url(#p) blue"/></pattern><pattern id="p" href="#base"><rect width="5" height="5" fill="red"/></pattern><rect x="0" y="0" width="60" height="40" fill="url(#p)"/></svg>"##;

/// C4 の 2 回目のレビューの照らし（ADR-150）：同じ節の塗りと線が同じ鍵のタイルを違う写しで使う窓、使われない中身（上書きされた
/// 鎖の元・代わりの色になる pattern）の非スケーリングの線と輪で取り除いた塗りでは断らない（使われれば断る）、見積もりの段の
/// 表の山（倍率の頭 8 通りの描く段まで：見積もり ≥ 実際）、描く節の数はタイルの描き直しを含む（値は Chrome の乗算済みの画素）。
#[test]
fn patterns_follow_review2() {
    let p = pixel_at(S1);
    assert_eq!(p(35, 35), [0, 0, 255, 255]);
    assert_eq!(p(40, 40), [255, 0, 0, 255]);
    assert_eq!(p(31, 31), [0, 0, 255, 255]);
    assert_eq!(p(30, 38), [255, 255, 0, 255]);
    let p = pixel_at(S2);
    assert_eq!(p(12, 12), [255, 0, 0, 255]);
    assert_eq!(p(20, 20), [255, 0, 0, 255]);
    assert_eq!(p(25, 22), [255, 0, 0, 255]);
    for doc in [NSU1, NSU3, NSU4] {
        let p = pixel_at(doc);
        assert_eq!(p(2, 2), [255, 0, 0, 255], "{doc}");
        assert_eq!(p(7, 7), [0, 0, 0, 0], "{doc}");
    }
    assert_eq!(pixel_at(NSU2)(30, 20), [0, 128, 0, 255]);
    // 使われる中身なら断る
    let nyet = |doc: &str| match build(doc) {
        Err(Error::Unsupported(u)) => match u.feature {
            Feature::NotYet(l) => l,
            f => panic!("{f:?}"),
        },
        r => panic!("{:?}", r.map(|t| t.nodes.len())),
    };
    assert_eq!(
        nyet(&NSU1.replace("href=\"#base\"><rect width=\"5\" height=\"5\" fill=\"red\"/>", "href=\"#base\">")),
        Later::Pattern
    );
    assert_eq!(nyet(&NSU3.replace("url(#p)", "url(#base)")), Later::Pattern);
    assert_eq!(nyet(&NSU2.replace("width=\"0\"", "width=\"10\"")), Later::Pattern);
    // 描く木の輪で取り除いた塗り・まだ描かない塗りは、使われない型紙に置いても描く木の節なら断る
    assert_eq!(
        nyet(&svg(
            "<linearGradient id=\"g\"><stop/></linearGradient><mask id=\"m\" color-interpolation=\"linearRGB\"><rect width=\"5\" height=\"5\" fill=\"url(#g)\"/></mask><pattern id=\"q\" width=\"0\" height=\"1\"><rect width=\"5\" height=\"5\" mask=\"url(#m)\"/></pattern><rect width=\"5\" height=\"5\" fill=\"url(#q) red\" mask=\"url(#m)\"/>"
        )),
        Later::Gradient
    );
    assert!(
        build(&svg(
            "<linearGradient id=\"g\"><stop/></linearGradient><mask id=\"m\" color-interpolation=\"linearRGB\"><rect width=\"5\" height=\"5\" fill=\"url(#g)\"/></mask><pattern id=\"q\" width=\"0\" height=\"1\"><rect width=\"5\" height=\"5\" mask=\"url(#m)\"/></pattern><rect width=\"5\" height=\"5\" fill=\"url(#q) red\"/>"
        ))
        .is_ok()
    );
    // 見積もりの段の表の山：キャンバスの外の項目が違う倍率で同じ pattern を塗る（タイルが多い）
    for n in [33usize, 257] {
        let mut doc = String::from(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20"><defs><pattern id="p" width="10" height="10" patternUnits="userSpaceOnUse"><rect x="50" y="50" width="5" height="5"/></pattern></defs>"##,
        );
        for i in 0..n {
            doc.push_str(&format!(
                "<rect x=\"-500\" y=\"-500\" width=\"5\" height=\"5\" fill=\"url(#p)\" transform=\"scale({})\"/>",
                1.0 + i as f64 * 0.1
            ));
        }
        doc.push_str("</svg>");
        // ファズの上限の内（見積もりで断ると計画の山を照らさない）
        let t = build(&doc).unwrap();
        for s in [1.0, 2.0] {
            let opts = crate::plan::RenderOptions { scale: s, limits: crate::fuzzing::FUZZ_RENDER_LIMITS };
            assert!(t.estimate(&opts, &Never).is_ok(), "{n} {s}");
        }
        for head in 0u8..8 {
            let mut data = vec![head, 0, 0, 0];
            data.extend_from_slice(doc.as_bytes());
            assert_eq!(crate::fuzzing::render_ops(&data).check, crate::fuzzing::Check::Ok, "{n} {head}");
        }
    }
    // 描く節の数：中身 50 節の pattern を違う倍率で 30 回使うと、木の節は 130 でも描く節は 1530
    let mut doc = String::from(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="300" height="300"><defs><pattern id="p" width="10" height="10" patternUnits="userSpaceOnUse">"##,
    );
    for i in 0..50 {
        doc.push_str(&format!("<rect x=\"{}\" y=\"{}\" width=\"1\" height=\"1\"/>", i % 7, i / 7));
    }
    doc.push_str("</pattern></defs>");
    for i in 0..30 {
        doc.push_str(&format!(
            "<rect width=\"5\" height=\"5\" fill=\"url(#p)\" transform=\"translate({} {}) scale({})\"/>",
            (i % 6) * 50,
            (i / 6) * 50,
            1.0 + i as f64 * 0.2
        ));
    }
    doc.push_str("</svg>");
    let t = build(&doc).unwrap();
    assert_eq!(t.nodes.len(), 130);
    let opts = |render_nodes: u64| crate::plan::RenderOptions {
        limits: crate::limits::RenderLimits { render_nodes, ..crate::limits::RenderLimits::DEFAULT },
        ..crate::plan::RenderOptions::DEFAULT
    };
    match t.estimate(&opts(200), &Never) {
        Err(Error::Limit(l)) => assert_eq!((l.resource, l.needed), (crate::error::Resource::RenderNodes, 1530)),
        r => panic!("{r:?}"),
    }
    assert!(t.estimate(&opts(1530), &Never).is_ok());
}

/// base の中身はまだ描かない要素（offset-path）。
const U1: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="60" height="40"><pattern id="base" patternUnits="userSpaceOnUse" width="10" height="10"><rect width="5" height="5" style="offset-path: path('M0 0 L12 12')"/></pattern><pattern id="p" href="#base"><rect width="5" height="5" fill="red"/></pattern><rect width="60" height="40" fill="url(#p)"/></svg>"##;
const U2: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="60" height="40"><pattern id="z" patternUnits="userSpaceOnUse" width="0" height="10"><rect width="5" height="5" style="transform-box: fill-box; transform: rotate(10deg)"/></pattern><rect width="60" height="40" fill="url(#z) green"/></svg>"##;
const U3: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="60" height="40"><marker id="mk"><rect width="3" height="3"/></marker><pattern id="base" patternUnits="userSpaceOnUse" width="10" height="10"><path d="M0 0 L5 5" stroke="black" marker-end="url(#mk)"/></pattern><pattern id="p" href="#base"><rect width="5" height="5" fill="red"/></pattern><rect width="60" height="40" fill="url(#p)"/></svg>"##;
const U4: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="60" height="40"><pattern id="base" patternUnits="userSpaceOnUse" width="10" height="10"><svg width="3" height="3" overflow="hidden"><rect width="5" height="5"/></svg></pattern><pattern id="p" href="#base"><rect width="5" height="5" fill="red"/></pattern><rect width="60" height="40" fill="url(#p)"/></svg>"##;

/// C4 の 3 回目のレビューの照らし（ADR-151）：使われない pattern の中身のまだ描かない要素（offset-path・transform-box・marker・切り取りの
/// ある入れ子の svg）では断らない（使われれば同じ種類で断る）、子を持つ pattern どうしの href だけの輪は pattern の数に比例する
/// 手間で見つけて断る（見積もりの内。前の rev と同じ NotYet）（値は Chrome の乗算済みの画素）。
#[test]
fn patterns_follow_review3() {
    for doc in [U1, U3, U4] {
        let p = pixel_at(doc);
        assert_eq!(p(2, 2), [255, 0, 0, 255], "{doc}");
        assert_eq!(p(7, 7), [0, 0, 0, 0], "{doc}");
    }
    assert_eq!(pixel_at(U2)(30, 20), [0, 128, 0, 255]);
    let nyet = |doc: &str| match build(doc) {
        Err(Error::Unsupported(u)) => match u.feature {
            Feature::NotYet(l) => l,
            f => panic!("{f:?}"),
        },
        r => panic!("{:?}", r.map(|t| t.nodes.len())),
    };
    // 使われる中身なら同じ種類で断る
    let direct = |doc: &str| doc.replace("fill=\"url(#p)\"", "fill=\"url(#base)\"");
    assert_eq!(nyet(&direct(U1)), Later::CssTransform);
    // marker は描く（C5）
    assert!(build(&direct(U3)).is_ok());
    // 入れ子の svg の切り取りは描く（C6）
    assert!(build(&direct(U4)).is_ok());
    // pattern の中身の図形の transform-box も描く（C6）
    assert!(build(&U2.replace("width=\"0\"", "width=\"10\"")).is_ok());
    // 描く木のまだ描かない要素は前と同じにその場で断る
    assert_eq!(
        nyet(&svg("<rect width=\"5\" height=\"5\" style=\"offset-path: path('M0 0 L12 12')\"/>")),
        Later::CssTransform
    );
    // href だけの輪：子を持つ pattern の組 100 と、自分を指す 1000（見積もりが通れば build は NotYet）
    let mut loops = String::from(r##"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20"><defs>"##);
    for i in 0..100 {
        loops.push_str(&format!(
            "<pattern id=\"a{i}\" href=\"#b{i}\" width=\"10\" height=\"10\" patternUnits=\"userSpaceOnUse\"><rect width=\"5\" height=\"5\"/></pattern><pattern id=\"b{i}\" href=\"#a{i}\"><rect width=\"5\" height=\"5\"/></pattern>"
        ));
    }
    loops.push_str("</defs>");
    for i in 0..100 {
        loops.push_str(&format!("<rect width=\"5\" height=\"5\" fill=\"url(#a{i}) red\"/>"));
    }
    loops.push_str("</svg>");
    let mut selfs = String::from(r##"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20"><defs>"##);
    for i in 0..1000 {
        selfs.push_str(&format!(
            "<pattern id=\"a{i}\" href=\"#a{i}\" width=\"10\" height=\"10\" patternUnits=\"userSpaceOnUse\"><rect width=\"5\" height=\"5\"/></pattern>"
        ));
    }
    selfs.push_str("</defs>");
    for i in 0..1000 {
        selfs.push_str(&format!("<rect width=\"5\" height=\"5\" fill=\"url(#a{i}) red\"/>"));
    }
    selfs.push_str("</svg>");
    for doc in [&loops, &selfs] {
        let d = crate::doc::parse(doc.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
        assert!(d.estimate_build(&crate::Resources::NONE, &Never).is_ok());
        match d.build(&crate::Resources::NONE, &Never) {
            Err(Error::Unsupported(u)) => assert_eq!(u.feature, Feature::NotYet(Later::Pattern)),
            r => panic!("{:?}", r.map(|t| t.nodes.len())),
        }
        assert_eq!(crate::fuzzing::build_ops(doc.as_bytes()).check, crate::fuzzing::Check::Ok);
    }
}

const G1: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="80" height="40"><pattern id="p" patternUnits="userSpaceOnUse" width="50" height="50"><rect width="25.0" height="50" fill="blue"/></pattern><rect width="133.33333333333334" height="66.66666666666667" fill="url(#p)" transform="scale(0.6)"/></svg>"##;
const G2: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="80" height="40"><pattern id="p" patternUnits="userSpaceOnUse" width="25" height="25"><rect width="7.5" height="25" fill="blue"/></pattern><rect width="1000" height="1000" fill="url(#p)" transform="scale(0.28)"/></svg>"##;
const G3: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="130" height="100"><pattern id="p" patternUnits="userSpaceOnUse" width="400" height="300" patternTransform="scale(0.3)"><rect width="200" height="150" fill="blue"/></pattern><rect width="130" height="100" fill="url(#p)"/></svg>"##;

/// C4 の 4 回目のレビューの照らし（ADR-152）：格子の辺は f32 で切り上げる（50 × 0.6 は f32 で 30.000001 なので 31、25 × 0.28 は
/// f32 で 7 ちょうどなので 7。Chrome と同じ）。型紙の印は描く木の mask の中身・入れ子の pattern・use から使われても断り、visit の
/// ほかの種類も使われない中身では断らない（値は Chrome の乗算済みの画素）。
#[test]
fn patterns_follow_review4() {
    let p = pixel_at(G1);
    assert_eq!([p(13, 5), p(14, 5), p(15, 5), p(16, 5)], [[0, 0, 255, 255], [0, 0, 194, 194], [0, 0, 62, 62], [0; 4]]);
    let p = pixel_at(G2);
    assert_eq!([p(1, 5), p(2, 5), p(3, 5)], [[0, 0, 255, 255], [0, 0, 26, 26], [0; 4]]);
    let p = pixel_at(G3);
    assert_eq!([p(59, 5), p(60, 5), p(61, 5)], [[0, 0, 192, 192], [0, 0, 63, 63], [0; 4]]);
    assert_eq!((p(5, 89), p(5, 90)), ([0; 4], [0, 0, 255, 255]));
    let nyet = |doc: &str| match build(doc) {
        Err(Error::Unsupported(u)) => match u.feature {
            Feature::NotYet(l) => l,
            f => panic!("{f:?}"),
        },
        r => panic!("{:?}", r.map(|t| t.nodes.len())),
    };
    let checked = |doc: &str| assert_eq!(crate::fuzzing::build_ops(doc.as_bytes()).check, crate::fuzzing::Check::Ok);
    // 印のある型紙（U1 の base）を、描く木の mask の中身・入れ子の pattern の中身・use の中身・直接から使う
    let uses = [
        r##"<mask id="m"><rect width="60" height="40" fill="url(#base)"/></mask><rect width="60" height="40" fill="red" mask="url(#m)"/>"##,
        r##"<pattern id="q" patternUnits="userSpaceOnUse" width="20" height="20"><rect width="20" height="20" fill="url(#base)"/></pattern><rect width="60" height="40" fill="url(#q)"/>"##,
        r##"<defs><rect id="r" width="60" height="40" fill="url(#base)"/></defs><use href="#r"/>"##,
        r##"<rect width="60" height="40" fill="url(#base)"/>"##,
    ];
    for u in uses {
        let doc = U1.replace(r##"<rect width="60" height="40" fill="url(#p)"/>"##, u);
        assert_eq!(nyet(&doc), Later::CssTransform, "{u}");
        checked(&doc);
    }
    // visit のほかの種類：上書きされた鎖の元の中身なら描き、直接使えば断る
    let m = r##"<mask id="mm" maskUnits="userSpaceOnUse" x="0" y="0" width="10" height="10"><rect width="10" height="10" fill="#fff"/></mask>"##;
    for (el, l) in [
        (r##"<rect width="5" height="5" style="clip-path: shape(from 0 0, line to 5px 5px)"/>"##, Later::Clip),
        (r##"<rect width="5" height="5" style="offset-path: path('M0 0 L12 12')"/>"##, Later::CssTransform),
        (r##"<rect width="5" height="5" mask="url(#mm) calc(10)"/>"##, Later::Mask),
    ] {
        let doc = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="60" height="40">{m}<pattern id="base" patternUnits="userSpaceOnUse" width="10" height="10">{el}</pattern><pattern id="p" href="#base"><rect width="5" height="5" fill="red"/></pattern><rect width="60" height="40" fill="url(#p)"/></svg>"##
        );
        assert_eq!(pixel_at(&doc)(2, 2), [255, 0, 0, 255], "{el}");
        checked(&doc);
        let direct = doc.replace("fill=\"url(#p)\"", "fill=\"url(#base)\"");
        assert_eq!(nyet(&direct), l, "{el}");
        checked(&direct);
    }
}

/// 型紙の印の符号：`Later` のどの種類にも符号があり、符号から同じ種類に戻る（種類が増えたら表に足す）。
#[test]
fn every_later_has_a_template_code() {
    let all = [
        Later::Gradient,
        Later::Pattern,
        Later::Opacity,
        Later::Clip,
        Later::Mask,
        Later::Blend,
        Later::Marker,
        Later::Viewport,
        Later::Filter,
        Later::TransformBox,
        Later::CssTransform,
        Later::BackgroundImage,
        Later::Supports,
        Later::DisplayContents,
        Later::WritingMode,
        Later::Text,
        Later::TextPath,
        Later::TextDecoration,
        Later::Baseline,
        Later::VerticalText,
        Later::Direction,
        Later::RegisteredProperty,
    ];
    // 種類が増えたらこの match が組めなくなる（表と試験を足す）
    for l in all {
        match l {
            Later::Gradient
            | Later::Pattern
            | Later::Opacity
            | Later::Clip
            | Later::Mask
            | Later::Blend
            | Later::Marker
            | Later::Viewport
            | Later::Filter
            | Later::TransformBox
            | Later::CssTransform
            | Later::BackgroundImage
            | Later::Supports
            | Later::DisplayContents
            | Later::WritingMode
            | Later::Text
            | Later::TextPath
            | Later::TextDecoration
            | Later::Baseline
            | Later::VerticalText
            | Later::Direction
            | Later::RegisteredProperty => {}
        }
        let c = crate::tree::later_code(l).unwrap();
        assert_eq!(crate::tree::code_later(c), Some(l));
    }
    assert_eq!(crate::tree::code_later(0), None);
    assert_eq!(crate::tree::code_later(23), None);
}

const C1: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="40" viewBox="0 0 100 100"><pattern id="p" patternUnits="userSpaceOnUse" width="100" height="100" patternTransform="scale(0.4)"><rect width="50" height="100" fill="blue"/></pattern><rect width="100" height="100" fill="url(#p)"/></svg>"##;
const C2: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><pattern id="i" patternUnits="userSpaceOnUse" width="20" height="20" patternTransform="rotate(30)"><rect width="10" height="20" fill="red"/></pattern><pattern id="o" patternUnits="userSpaceOnUse" width="100" height="100" patternTransform="scale(0.7)"><rect width="100" height="100" fill="url(#i)"/></pattern><rect width="100" height="100" fill="url(#o)"/></svg>"##;
const C3: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="70" height="70" viewBox="0 0 100 100"><pattern id="p" patternUnits="userSpaceOnUse" width="20" height="20" patternTransform="rotate(30)"><rect width="10" height="20" fill="blue"/></pattern><rect width="100" height="100" fill="url(#p)"/></svg>"##;
const C4: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><pattern id="p" width="0.3" height="0.3"><rect width="15" height="30" fill="blue"/></pattern><rect width="100" height="100" fill="url(#p)"/></svg>"##;
const C5: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><pattern id="p" patternUnits="userSpaceOnUse" width="20" height="20" patternTransform="rotate(30) scale(0.7)"><rect width="10" height="20" fill="blue"/></pattern><rect width="100" height="100" fill="url(#p)"/></svg>"##;
const C6: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="1700" height="10"><pattern id="p" patternUnits="userSpaceOnUse" width="3344" height="3344"><rect width="1672" height="3344" fill="blue"/></pattern><rect width="1700" height="10" fill="url(#p)"/></svg>"##;

/// C4 の 5 回目のレビューの照らし（ADR-153）：格子の線形の部分は因子を f32 に丸めて項ごとに倍精度で掛けて足し f32 に丸める
/// （根の viewBox × patternTransform・入れ子・回転）、objectBoundingBox のタイルは箱の点と割合を f32 にして f32 で求める、2048² の
/// 縮めも f32（3344² は 2049²）（値は Chrome の乗算済みの画素）。
#[test]
fn patterns_follow_review5() {
    let p = pixel_at(C1);
    assert_eq!((p(7, 0), p(8, 0)), ([0, 0, 195, 195], [0, 0, 60, 60]));
    let p = pixel_at(C2);
    assert_eq!((p(7, 0), p(8, 0)), ([192, 0, 0, 192], [0; 4]));
    let p = pixel_at(C3);
    assert_eq!((p(7, 0), p(8, 0)), ([0, 0, 192, 192], [0; 4]));
    let p = pixel_at(C4);
    assert_eq!((p(14, 0), p(15, 0)), ([0, 0, 194, 194], [0, 0, 62, 62]));
    let p = pixel_at(C5);
    assert_eq!((p(7, 0), p(8, 0)), ([0, 0, 163, 163], [0, 0, 44, 44]));
    let p = pixel_at(C6);
    assert_eq!((p(1671, 0), p(1672, 0)), ([0, 0, 167, 167], [0, 0, 89, 89]));
}

const B1: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="140" height="140"><pattern id="p" width="0.25" height="0.25"><rect x="8.1" y="8.1" width="15" height="30" fill="blue"/></pattern><rect x="8.1" y="8.1" width="120" height="120" fill="url(#p)"/></svg>"##;
const B2: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="140" height="140"><pattern id="p" width="0.25" height="0.25"><rect x="8.1" y="8.1" width="15" height="30" fill="blue"/></pattern><path d="M8.1 8.1H128.1V128.1H8.1Z" fill="url(#p)"/></svg>"##;
const B3: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="140" height="140"><pattern id="p" width="0.25" height="0.25"><rect x="8.1" y="8.1" width="15" height="30" fill="blue"/></pattern><circle cx="68.1" cy="68.1" r="60" fill="url(#p)"/></svg>"##;

/// C4 の 6 回目のレビューの照らし（ADR-154）：objectBoundingBox の pattern の f32 の箱は形ごと（rect は属性の幅：0.25 × 120 で
/// 30。同じ形の path は点の両端の差：0.25 × (f32(128.1) − f32(8.1)) で 30.000002 なので 31。circle は 2·f32(r)）。値は Chrome の
/// 乗算済みの画素（双線形の重みがちょうど半分の点の丸めで 1 違う：前からの差。ADR-154 (3)）。
#[test]
fn patterns_follow_review6() {
    let near = |got: [u8; 4], want: [u8; 4]| got.iter().zip(want).all(|(&g, w)| g.abs_diff(w) <= 1);
    let b = |v: u8| [0, 0, v, v];
    for (doc, y, xs, want) in [
        (B1, 20, [15, 16, 30, 31], [0, 207, 255, 49]),
        (B2, 20, [15, 16, 30, 31], [24, 178, 234, 71]),
        (B3, 50, [46, 47, 60, 61], [207, 253, 255, 49]),
    ] {
        let p = pixel_at(doc);
        for (x, w) in xs.into_iter().zip(want) {
            assert!(near(p(x, y), b(w)), "{doc} ({x}, {y}) {:?} {w}", p(x, y));
        }
    }
}

/// objectBoundingBox の f32 の箱の続き（C4 の 7 回目のレビュー。ADR-155）：ellipse は横と縦の半径をそれぞれ使い（内側の画素は
/// Chrome と ±1）、中身の倍率（patternContentUnits）もタイルと同じ f32 の箱（幅 0.1 の rect は f32 の 0.1）。
#[test]
fn pattern_boxes_follow_review7() {
    let doc = r##"<svg xmlns="http://www.w3.org/2000/svg" width="140" height="140"><pattern id="p" width="0.25" height="0.25"><rect x="8.1" y="8.1" width="15" height="30" fill="blue"/></pattern><ellipse cx="68.1" cy="68.1" rx="60" ry="40.1" fill="url(#p)"/></svg>"##;
    let p = pixel_at(doc);
    for (y, want) in [(35u32, 47u8), (36, 182), (55, 40), (56, 175)] {
        let got = p(60, y);
        assert!(got[3].abs_diff(want) <= 1 && got[2] == got[3], "(60, {y}) {got:?} {want}");
    }
    let t = build(&svg(
        r##"<pattern id="p" width="1" height="1" patternContentUnits="objectBoundingBox"><rect width="0.5" height="0.5"/></pattern><rect width="0.1" height="0.1" fill="url(#p)"/>"##,
    ))
    .unwrap();
    let rec = t.paints.as_slice().iter().find(|r| r.kind == crate::tree::GRAD_PATTERN).unwrap();
    assert_eq!((rec.geom[0], rec.geom[3]), (f64::from(0.1f32), f64::from(0.1f32)));
    assert_eq!(rec.tile, [f64::from(0.1f32), f64::from(0.1f32)]);
}

/// C5（marker）：Chrome の照らし（scratchpad の c5-probe。ADR-156）。文脈の塗りは付けた要素の色だけ（fill-opacity は掛けない。
/// 中身の fill-opacity は掛ける。currentColor は中身の color）、marker の要素の clip-path・opacity は効き transform は効かない、
/// 付けた要素の不透明度の群に marker も入る、paint-order の markers、markerUnits=strokeWidth は線が none でも stroke-width、
/// visibility: hidden の要素は描かない、置き場所（display: none の marker は描き、display: none の defs・選ばれない switch の中は
/// 描かない）、clipPath の中は使わない、中身の継承は marker の文書の位置から、paint-order の 2 度書きは壊れた値（値は乗算済み）。
#[test]
#[allow(clippy::type_complexity)]
fn markers_follow_chrome() {
    for (doc, pts) in [
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><marker id="m" markerWidth="10" markerHeight="10" refX="5" refY="5" markerUnits="userSpaceOnUse"><rect width="10" height="10" fill="context-fill" /></marker><path d="M20 50 L80 50" fill="red" fill-opacity="0.5" stroke="black" stroke-width="2" marker-start="url(#m)"/></svg>"##,
            vec![((17, 47), [255, 0, 0, 255])],
        ),
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><marker id="m" markerWidth="10" markerHeight="10" refX="5" refY="5" markerUnits="userSpaceOnUse"><rect width="10" height="10" fill="context-fill" fill-opacity="0.5"/></marker><path d="M20 50 L80 50" fill="red" stroke="black" stroke-width="2" marker-start="url(#m)"/></svg>"##,
            vec![((17, 47), [128, 0, 0, 128])],
        ),
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><marker id="m" markerWidth="10" markerHeight="10" refX="5" refY="5" markerUnits="userSpaceOnUse"><rect width="10" height="10" fill="context-fill" /></marker><path d="M20 50 L80 50" fill="currentColor" color="green" stroke="black" stroke-width="2" marker-start="url(#m)"/></svg>"##,
            vec![((17, 47), [0, 0, 0, 255])],
        ),
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><marker id="m" markerWidth="10" markerHeight="10" refX="5" refY="5" markerUnits="userSpaceOnUse"><rect width="10" height="10" fill="context-stroke" /></marker><path d="M20 50 L80 50" fill="red" marker-start="url(#m)"/></svg>"##,
            vec![((17, 47), [0, 0, 0, 0])],
        ),
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><clipPath id="cc"><rect width="5" height="10"/></clipPath><marker id="m" clip-path="url(#cc)" markerWidth="10" markerHeight="10" refX="5" refY="5" markerUnits="userSpaceOnUse"><rect width="10" height="10" fill="blue"/></marker><path d="M20 50 L80 50" stroke="black" stroke-width="2" marker-start="url(#m)" marker-end="url(#m)"/></svg>"##,
            vec![((17, 47), [0, 0, 255, 255]), ((23, 53), [0, 0, 0, 0])],
        ),
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><marker id="m" opacity="0.5" markerWidth="10" markerHeight="10" refX="5" refY="5" markerUnits="userSpaceOnUse"><rect width="10" height="10" fill="blue"/></marker><path d="M20 50 L80 50" stroke="black" stroke-width="2" marker-start="url(#m)" marker-end="url(#m)"/></svg>"##,
            vec![((17, 47), [0, 0, 128, 128])],
        ),
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><marker id="m" transform="translate(30 30)" markerWidth="10" markerHeight="10" refX="5" refY="5" markerUnits="userSpaceOnUse"><rect width="10" height="10" fill="blue"/></marker><path d="M20 50 L80 50" stroke="black" stroke-width="2" marker-start="url(#m)" marker-end="url(#m)"/></svg>"##,
            vec![((17, 47), [0, 0, 255, 255])],
        ),
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><marker id="m" markerWidth="10" markerHeight="10" refX="5" refY="5" markerUnits="userSpaceOnUse"><rect width="10" height="10" fill="blue" fill-opacity="1"/></marker><path d="M20 50 L80 50" stroke="red" stroke-width="10" opacity="0.5" marker-start="url(#m)"/></svg>"##,
            vec![((20, 50), [0, 0, 128, 128])],
        ),
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><marker id="m" markerWidth="10" markerHeight="10" refX="5" refY="5" markerUnits="userSpaceOnUse"><rect width="10" height="10" fill="blue"/></marker><path d="M20 50 L80 50" stroke="red" stroke-width="12" paint-order="markers stroke" marker-start="url(#m)"/></svg>"##,
            vec![((20, 50), [255, 0, 0, 255]), ((17, 47), [0, 0, 255, 255])],
        ),
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><marker id="m" markerWidth="4" markerHeight="4" refX="2" refY="2"><rect width="4" height="4" fill="blue"/></marker><path d="M20 50 L80 50" stroke="none" stroke-width="5" marker-start="url(#m)"/></svg>"##,
            vec![((17, 47), [0, 0, 255, 255])],
        ),
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><marker id="m" markerWidth="4" markerHeight="4" refX="2" refY="2"><rect width="4" height="4" fill="blue"/></marker><path d="M20 50 L80 50" stroke="black" stroke-width="0" marker-start="url(#m)"/></svg>"##,
            vec![((17, 47), [0, 0, 0, 0])],
        ),
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><marker id="m" markerWidth="10" markerHeight="10" refX="5" refY="5" markerUnits="userSpaceOnUse"><rect width="10" height="10" fill="blue"/></marker><path visibility="hidden" d="M20 50 L80 50" stroke="black" stroke-width="2" marker-start="url(#m)" marker-end="url(#m)"/></svg>"##,
            vec![((17, 47), [0, 0, 0, 0])],
        ),
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><marker id="m" style="display:none" markerWidth="10" markerHeight="10" refX="5" refY="5" markerUnits="userSpaceOnUse"><rect width="10" height="10" fill="blue"/></marker><path d="M20 50 L80 50" stroke="black" stroke-width="2" marker-start="url(#m)" marker-end="url(#m)"/></svg>"##,
            vec![((17, 47), [0, 0, 255, 255])],
        ),
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><defs style="display:none"><marker id="m" markerWidth="10" markerHeight="10" refX="5" refY="5" markerUnits="userSpaceOnUse"><rect width="10" height="10" fill="blue"/></marker></defs><path d="M20 50 L80 50" stroke="black" stroke-width="2" marker-start="url(#m)"/></svg>"##,
            vec![((17, 47), [0, 0, 0, 0])],
        ),
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><switch><g systemLanguage="xx"><marker id="m" markerWidth="10" markerHeight="10" refX="5" refY="5" markerUnits="userSpaceOnUse"><rect width="10" height="10" fill="blue"/></marker></g><g/></switch><path d="M20 50 L80 50" stroke="black" stroke-width="2" marker-start="url(#m)"/></svg>"##,
            vec![((17, 47), [0, 0, 0, 0])],
        ),
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><g visibility="hidden"><marker id="m" markerWidth="10" markerHeight="10" refX="5" refY="5" markerUnits="userSpaceOnUse"><rect width="10" height="10" fill="blue"/></marker></g><path d="M20 50 L80 50" stroke="black" stroke-width="2" marker-start="url(#m)"/></svg>"##,
            vec![((17, 47), [0, 0, 0, 0])],
        ),
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><symbol id="s"><marker id="m" markerWidth="10" markerHeight="10" refX="5" refY="5" markerUnits="userSpaceOnUse"><rect width="10" height="10" fill="blue"/></marker></symbol><path d="M20 50 L80 50" stroke="black" stroke-width="2" marker-start="url(#m)"/></svg>"##,
            vec![((17, 47), [0, 0, 255, 255])],
        ),
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><marker id="m" markerWidth="10" markerHeight="10" refX="5" refY="5" markerUnits="userSpaceOnUse"><rect width="10" height="10" fill="blue"/></marker><clipPath id="c"><path d="M0 0 H100 V60 H0Z" marker-start="url(#m)"/></clipPath><rect width="100" height="100" fill="lime" clip-path="url(#c)"/></svg>"##,
            vec![((17, 47), [0, 255, 0, 255]), ((50, 50), [0, 255, 0, 255])],
        ),
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><g fill="green"><marker id="m" markerWidth="10" markerHeight="10" refX="5" refY="5" markerUnits="userSpaceOnUse"><rect width="10" height="10" /></marker></g><path d="M20 50 L80 50" stroke="black" stroke-width="2" marker-start="url(#m)" marker-end="url(#m)"/></svg>"##,
            vec![((17, 47), [0, 128, 0, 255])],
        ),
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><marker id="m" markerWidth="10" markerHeight="10" refX="5" refY="5" markerUnits="userSpaceOnUse"><rect width="10" height="10" /></marker><g fill="green"><path d="M20 50 L80 50" stroke="black" stroke-width="2" marker-start="url(#m)" marker-end="url(#m)"/></g></svg>"##,
            vec![((17, 47), [0, 0, 0, 255])],
        ),
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><marker id="m" markerWidth="10" markerHeight="10" refX="5" refY="5" markerUnits="userSpaceOnUse"><rect width="10" height="10" fill="blue"/></marker><rect x="20" y="20" width="60" height="60" fill="lime" stroke="red" stroke-width="20" paint-order="stroke stroke"/><path d="M20 50 L80 50" stroke="red" stroke-width="12" fill="lime" paint-order="stroke stroke" marker-start="url(#m)"/></svg>"##,
            vec![((25, 40), [255, 0, 0, 255])],
        ),
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><marker id="m" markerWidth="10" markerHeight="10" refX="5" refY="5" markerUnits="userSpaceOnUse"><rect width="10" height="10" fill="blue"/></marker><rect x="20" y="20" width="60" height="60" fill="lime" stroke="red" stroke-width="20" paint-order="fill markers"/><path d="M20 50 L80 50" stroke="red" stroke-width="12" fill="lime" paint-order="fill markers" marker-start="url(#m)"/></svg>"##,
            vec![((20, 50), [255, 0, 0, 255]), ((17, 47), [0, 0, 255, 255])],
        ),
        // C5 の 1 回目のレビュー：片方だけの塗りの付けた要素の不透明度は畳まない（marker も群の中）
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><marker id="m" markerWidth="20" markerHeight="20" refX="10" refY="10" markerUnits="userSpaceOnUse"><rect width="20" height="20" fill="blue"/></marker><path d="M20 20 L80 20" fill="none" stroke="red" stroke-width="4" opacity="0.5" marker-end="url(#m)"/></svg>"##,
            vec![((80, 20), [0, 0, 128, 128]), ((50, 20), [128, 0, 0, 128])],
        ),
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><marker id="m" markerWidth="20" markerHeight="20" refX="10" refY="10" markerUnits="userSpaceOnUse"><rect width="20" height="20" fill="blue"/></marker><g opacity="0.5"><path d="M20 20 L80 20" fill="none" stroke="red" stroke-width="4" marker-end="url(#m)"/></g></svg>"##,
            vec![((80, 20), [0, 0, 128, 128])],
        ),
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><marker id="m" markerWidth="20" markerHeight="20" refX="10" refY="10" markerUnits="userSpaceOnUse"><rect width="20" height="20" fill="blue"/></marker><defs><path id="p" d="M20 20 L80 20" fill="none" stroke="red" stroke-width="4" marker-end="url(#m)"/></defs><use href="#p" opacity="0.5"/></svg>"##,
            vec![((80, 20), [0, 0, 128, 128])],
        ),
        // 文脈の塗りの節に畳んだ不透明度（marker の要素・中の g・節自身）
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><marker id="m" opacity="0.5" markerWidth="10" markerHeight="10" refX="5" refY="5" markerUnits="userSpaceOnUse"><rect width="10" height="10" fill="context-stroke"/></marker><path d="M20 50 L80 50" stroke="red" fill="green" marker-start="url(#m)"/></svg>"##,
            vec![((17, 47), [128, 0, 0, 128])],
        ),
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><marker id="m" markerWidth="10" markerHeight="10" refX="5" refY="5" markerUnits="userSpaceOnUse"><g opacity="0.5"><rect width="10" height="10" fill="context-stroke"/></g></marker><path d="M20 50 L80 50" stroke="red" fill="green" marker-start="url(#m)"/></svg>"##,
            vec![((17, 47), [128, 0, 0, 128])],
        ),
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><marker id="m" markerWidth="10" markerHeight="10" refX="5" refY="5" markerUnits="userSpaceOnUse"><rect width="10" height="10" opacity="0.5" fill="context-stroke"/></marker><path d="M20 50 L80 50" stroke="red" fill="green" marker-start="url(#m)"/></svg>"##,
            vec![((17, 47), [128, 0, 0, 128])],
        ),
        // 箱の切り取りの縁にちょうど乗る画素の中心：左と上は外、右と下は内（Skia と同じ）
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><marker id="m" markerWidth="20" markerHeight="10" refX="0" refY="0" markerUnits="userSpaceOnUse"><rect x="-5" y="-5" width="40" height="30" fill="blue"/></marker><path d="M30.5 40.5 L80 40.5" marker-start="url(#m)"/></svg>"##,
            vec![
                ((30, 40), [0, 0, 0, 0]),
                ((31, 41), [0, 0, 255, 255]),
                ((50, 50), [0, 0, 255, 255]),
                ((51, 51), [0, 0, 0, 0]),
            ],
        ),
        // 移動だけのパスと点 1 つの polyline・polygon の marker（頂点 1 つは終わりだけ。polygon は閉じる区間で 2 つ）
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><marker id="m" markerWidth="10" markerHeight="10" refX="5" refY="5" markerUnits="userSpaceOnUse"><rect width="10" height="10" fill="blue"/></marker><path d="M40 40 M60 60" marker-start="url(#m)" marker-end="url(#m)"/></svg>"##,
            vec![((40, 40), [0, 0, 255, 255]), ((60, 60), [0, 0, 255, 255]), ((50, 50), [0, 0, 0, 0])],
        ),
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><marker id="s" markerWidth="6" markerHeight="6" refX="3" refY="3" markerUnits="userSpaceOnUse"><rect width="6" height="6" fill="green"/></marker><marker id="e" markerWidth="6" markerHeight="6" refX="0" refY="3" markerUnits="userSpaceOnUse" orient="auto"><rect width="6" height="6" fill="blue"/></marker><polyline points="30,70" marker-start="url(#s)" marker-end="url(#e)"/></svg>"##,
            vec![((28, 70), [0, 0, 0, 0]), ((31, 72), [0, 0, 255, 255])],
        ),
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><marker id="s" markerWidth="6" markerHeight="6" refX="3" refY="3" markerUnits="userSpaceOnUse"><rect width="6" height="6" fill="green"/></marker><marker id="e" markerWidth="6" markerHeight="6" refX="0" refY="3" markerUnits="userSpaceOnUse" orient="auto"><rect width="6" height="6" fill="blue"/></marker><polygon points="70,70" marker-start="url(#s)" marker-end="url(#e)"/></svg>"##,
            vec![((68, 70), [0, 128, 0, 255]), ((71, 72), [0, 0, 255, 255])],
        ),
        // non-scaling-stroke の付けた要素：stroke-width を変形の倍率で割る
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><marker id="m" markerWidth="4" markerHeight="4" refX="2" refY="2"><rect width="4" height="4" fill="blue"/></marker><path d="M10 10 L40 20 L20 40" fill="none" stroke="black" stroke-width="2" transform="scale(2)" vector-effect="non-scaling-stroke" marker-end="url(#m)"/></svg>"##,
            vec![((40, 80), [0, 0, 255, 255]), ((45, 80), [0, 0, 0, 0]), ((36, 80), [0, 0, 255, 255])],
        ),
        // marker の要素の mix-blend-mode は使わない
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><rect width="100" height="100" fill="yellow"/><marker id="m" style="mix-blend-mode:difference" markerWidth="10" markerHeight="10" refX="5" refY="5" markerUnits="userSpaceOnUse"><rect width="10" height="10" fill="blue"/></marker><path d="M20 50 L80 50" stroke="black" marker-start="url(#m)"/></svg>"##,
            vec![((17, 47), [0, 0, 255, 255])],
        ),
        // 太さ 0 の線も文脈の塗り。marker の中身の use の文脈の塗りは付けた要素の塗り
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><marker id="m" markerWidth="10" markerHeight="10" refX="5" refY="5" markerUnits="userSpaceOnUse"><rect width="10" height="10" fill="context-stroke"/></marker><path d="M20 50 L80 50" stroke="red" stroke-width="0" marker-start="url(#m)"/></svg>"##,
            vec![((17, 47), [255, 0, 0, 255])],
        ),
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><defs><rect id="r" width="10" height="10" fill="context-fill"/></defs><marker id="m" markerWidth="10" markerHeight="10" refX="5" refY="5" markerUnits="userSpaceOnUse"><use href="#r" fill="context-stroke"/></marker><path d="M20 50 L80 50" stroke="red" fill="green" marker-start="url(#m)"/></svg>"##,
            vec![((17, 47), [255, 0, 0, 255])],
        ),
        // orient の言葉は前後の空白を許さない
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><marker id="m" orient="auto " markerWidth="10" markerHeight="4" refX="0" refY="2" markerUnits="userSpaceOnUse"><rect width="10" height="4" fill="blue"/></marker><path d="M50 50 L50 90" stroke="black" marker-start="url(#m)"/></svg>"##,
            vec![((55, 50), [0, 0, 255, 255])],
        ),
        // C5 の 2 回目のレビュー：markerUnits の前後の空白は許さない（既定の strokeWidth）。f32 であふれる orient は 0。z のあとの
        // 明示の同じ点への M は頂点
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><marker id="m" markerUnits=" userSpaceOnUse " markerWidth="10" markerHeight="10" refX="0" refY="0"><rect width="10" height="10" fill="blue"/></marker><path d="M20 20 L80 20" stroke="none" stroke-width="4" marker-start="url(#m)"/></svg>"##,
            vec![((35, 27), [0, 0, 255, 255])],
        ),
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><marker id="m" orient="1e300" markerWidth="20" markerHeight="20" refX="0" refY="0" markerUnits="userSpaceOnUse"><rect width="20" height="20" fill="blue"/></marker><path d="M50 50 L80 50" stroke="#000" marker-start="url(#m)"/></svg>"##,
            vec![((55, 55), [0, 0, 255, 255])],
        ),
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><marker id="a" viewBox="0 0 10 10" refX="0" refY="5" markerWidth="8" markerHeight="8" orient="auto" markerUnits="userSpaceOnUse"><path d="M0 0L10 5L0 10z" fill="#c00"/></marker><path d="M20 20 L80 20 L50 80 Z M20 20 L90 90" fill="none" marker-mid="url(#a)"/></svg>"##,
            vec![((20, 20), [204, 0, 0, 255])],
        ),
        // C5 の 4 回目のレビュー：orient の CSS の注釈は読まない（壊れた値で 0）
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200"><marker id="a" orient="45deg/**/" markerUnits="userSpaceOnUse" overflow="visible"><path d="M0 -8L40 0L0 8z" fill="red"/></marker><path d="M100 100" marker-end="url(#a)"/></svg>"##,
            vec![((120, 100), [255, 0, 0, 255]), ((115, 115), [0, 0, 0, 0])],
        ),
        // 表示の領域が空の marker（markerWidth・markerHeight が 0 以下）も overflow が visible・auto なら描く：viewBox を使わず、
        // refX・refY は中身の座標、切り取らない（Chrome と同じ。入れ子の marker の 4 回目のレビュー）
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200"><rect width="200" height="200" fill="#fff"/><marker id="a" markerUnits="userSpaceOnUse" overflow="visible" markerWidth="0" markerHeight="20" viewBox="0 0 12 12" refX="3" refY="3"><rect width="6" height="6" fill="red"/></marker><marker id="b" markerUnits="userSpaceOnUse" overflow="visible" markerWidth="-2" markerHeight="20" viewBox="0 0 12 12"><rect width="6" height="6" fill="green"/></marker><marker id="c" overflow="visible" markerWidth="0" refX="1"><rect width="2" height="2" fill="blue"/></marker><marker id="d" markerUnits="userSpaceOnUse" overflow="auto" markerWidth="0"><rect width="6" height="6" fill="purple"/></marker><path d="M50 20L100 20" stroke="#ccc" marker-start="url(#a)"/><path d="M50 60L100 60" stroke="#ccc" marker-start="url(#b)"/><path d="M50 100L100 100" stroke="#ccc" stroke-width="4" marker-start="url(#c)"/><path d="M50 140L100 140" stroke="#ccc" marker-start="url(#d)"/></svg>"##,
            vec![
                ((48, 18), [255, 0, 0, 255]),
                ((46, 16), [255, 255, 255, 255]),
                ((53, 62), [0, 128, 0, 255]),
                ((57, 62), [255, 255, 255, 255]),
                ((51, 101), [0, 0, 255, 255]),
                ((46, 96), [255, 255, 255, 255]),
                ((53, 142), [128, 0, 128, 255]),
                ((57, 142), [255, 255, 255, 255]),
            ],
        ),
    ] {
        let p = pixel_at(doc);
        for ((x, y), want) in pts {
            assert_eq!(p(x, y), want, "{doc} ({x}, {y})");
        }
    }
}

/// C5：marker の見積もり ≥ 実際（倍率の頭 8 通りの描く段まで）。頂点の多いパス・中身に mask・グラデーション・pattern・clip の
/// ある marker・pattern と mask の中の図形の marker・use の中身の marker・paint-order の間・大きな倍率。
#[test]
fn marker_estimates_hold() {
    let head = r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="120"><defs><linearGradient id="g"><stop offset="0" stop-color="red"/><stop offset="1" stop-color="blue"/></linearGradient><mask id="k"><rect width="10" height="10" fill="#888"/></mask><clipPath id="c"><circle cx="5" cy="5" r="4"/></clipPath><pattern id="pt" width="4" height="4" patternUnits="userSpaceOnUse"><rect width="2" height="2" fill="green"/></pattern><marker id="m" viewBox="0 0 10 10" refX="5" refY="5" markerWidth="6" markerHeight="6" orient="auto"><path d="M0 0L10 5L0 10z" fill="url(#g)" mask="url(#k)"/><rect width="4" height="4" fill="url(#pt)" clip-path="url(#c)"/><circle cx="5" cy="5" r="2" fill="context-stroke" stroke="context-fill"/></marker><marker id="o" markerWidth="8" markerHeight="8" opacity="0.5" clip-path="url(#c)" overflow="visible"><rect width="12" height="12" fill="blue"/></marker></defs>"##;
    let mut many = String::from("M5 5");
    for i in 0..60 {
        many.push_str(&format!(" L{} {}", 5 + (i * 7) % 110, 5 + (i * 13) % 110));
    }
    let bodies = [
        format!(r##"<path d="{many}" fill="none" stroke="black" marker-mid="url(#m)" marker-start="url(#o)" marker-end="url(#o)"/>"##),
        r##"<pattern id="pp" width="40" height="40" patternUnits="userSpaceOnUse"><path d="M5 5L30 30L5 30z" stroke="red" marker-mid="url(#m)"/></pattern><rect width="120" height="120" fill="url(#pp)"/>"##.to_string(),
        r##"<mask id="mm"><polyline points="10,10 60,60 110,10" stroke="white" stroke-width="4" marker-mid="url(#m)"/></mask><rect width="120" height="120" fill="red" mask="url(#mm)"/>"##.to_string(),
        r##"<path id="u" d="M10 10L50 50L90 10" fill="none" stroke="red" marker-mid="url(#m)"/><use href="#u" x="5" y="40"/><use href="#u" x="10" y="70" stroke="blue"/>"##.to_string(),
        r##"<path d="M10 60L60 60L110 60" stroke="red" stroke-width="12" paint-order="fill markers stroke" marker-mid="url(#m)" marker-end="url(#o)"/>"##.to_string(),
        r##"<g transform="scale(30)"><path d="M0.5 0.5L3 3L0.5 3" fill="none" stroke="red" stroke-width="0.2" marker-start="url(#m)" marker-mid="url(#m)" marker-end="url(#m)"/></g>"##.to_string(),
        r##"<g opacity="0.5"><circle cx="60" cy="60" r="40" fill="none" stroke="green" stroke-width="3" marker-start="url(#m)" marker-mid="url(#m)"/></g><rect x="10" y="10" width="50" height="30" rx="5" marker-start="url(#o)" marker-mid="url(#m)"/>"##.to_string(),
    ];
    // marker の要素のない文書の長い url の marker と、移動だけのパス（C5 の 2 回目のレビュー：木を作る段は marker の要素のない
    // 文書では url を引かない）
    let long = "a".repeat(2000);
    let mut nomarker = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="60" height="60"><g marker-start="url(#{long})" marker-end="url(#{long})">"##
    );
    for i in 0..50 {
        nomarker.push_str(&format!(r##"<path d="M{i} 1 L{i} 9 M{i} 20"/><path d="M{i} 30 M{i} 40"/>"##));
    }
    nomarker.push_str("</g></svg>");
    assert_eq!(crate::fuzzing::build_ops(nomarker.as_bytes()).check, crate::fuzzing::Check::Ok);
    let mut data = vec![0u8, 0, 0, 0];
    data.extend_from_slice(nomarker.as_bytes());
    assert_eq!(crate::fuzzing::render_ops(&data).check, crate::fuzzing::Check::Ok);
    for body in &bodies {
        let doc = format!("{head}{body}</svg>");
        assert!(build(&doc).is_ok(), "{body}");
        assert_eq!(crate::fuzzing::build_ops(doc.as_bytes()).check, crate::fuzzing::Check::Ok, "{body}");
        for h in 0u8..8 {
            let mut data = vec![h, 0, 0, 0];
            data.extend_from_slice(doc.as_bytes());
            let o = crate::fuzzing::render_ops(&data);
            assert_eq!(o.check, crate::fuzzing::Check::Ok, "{h} {body}");
            if h == 0 {
                assert!(o.reached && o.drew, "{} {body}", o.reached);
            }
        }
    }
}

/// C5 の 3 回目のレビュー：型紙の根の単位の属性は前後の空白を許さない（壊れた値で既定。Chrome と同じ）。長い単位の値と mask の
/// 領域の値を読む手間も木を作る段の見積もりの内。
#[test]
fn template_units_follow_chrome() {
    let h = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">"##;
    let p = pixel_at(&format!(
        r##"{h}<clipPath id="c" clipPathUnits=" objectBoundingBox "><rect width="0.5" height="0.5"/></clipPath><rect x="20" y="20" width="60" height="60" fill="green" clip-path="url(#c)"/></svg>"##
    ));
    assert_eq!((p(30, 30), p(50, 50)), ([0, 0, 0, 0], [0, 0, 0, 0]));
    let p = pixel_at(&format!(
        r##"{h}<mask id="m" maskUnits=" userSpaceOnUse " x="0" y="0" width="30" height="30"><rect width="100" height="100" fill="white"/></mask><rect x="20" y="20" width="60" height="60" fill="green" mask="url(#m)"/></svg>"##
    ));
    assert_eq!((p(25, 25), p(70, 70)), ([0, 128, 0, 255], [0, 128, 0, 255]));
    // 見積もりの段で断らない大きさで、木を作る段まで届いて確かめる（C5 の 4 回目のレビュー）。使われる mask の領域の長い数と、
    // marker の要素の長い属性（orient の空白・長い数・長い単位、refX・markerWidth・viewBox）も
    let long = "x".repeat(3000);
    let num = format!("{}1", "0".repeat(3000));
    let ws = " ".repeat(3000);
    let mut doc = format!(
        r##"{h}<clipPath id="c" clipPathUnits="{long}"><rect width="5" height="5"/></clipPath><mask id="k" maskUnits="{long}" maskContentUnits="{long}" x="{num}" y="{num}" width="{num}" height="{num}"><rect width="5" height="5" fill="white"/></mask><mask id="m2" x="{num}" y="{num}" width="{num}" height="{num}"/>"##
    );
    doc.push_str(&format!(
        r##"<marker id="a" orient="{ws}{num}deg{ws}" refX="{num}" markerWidth="{num}" viewBox="0 0 {num} {num}"><rect width="5" height="5"/></marker><marker id="b" orient="{long}"><rect width="5" height="5"/></marker>"##
    ));
    doc.push_str(
        r##"<rect width="9" height="9" clip-path="url(#c)" mask="url(#k)"/><path d="M1 1L9 9" stroke="red" marker-start="url(#a)" marker-end="url(#b)"/></svg>"##,
    );
    let o = crate::fuzzing::build_ops(doc.as_bytes());
    assert!(o.check == crate::fuzzing::Check::Ok && o.reached, "{:?} {}", o.check, o.reached);
}

/// 入れ子の marker（marker の中身の図形の marker）を描く（Chrome と同じ。輪は参照の段が文書の順に後ろ向きの参照を切る。文脈の
/// 塗りは外の文脈で順に解く。入れ子の marker の単位。照らしは scratchpad の c5n/p・c5n/q）。
#[test]
fn nested_markers_follow_chrome() {
    for (doc, pts) in [
        // 鎖（A → B → C）は 3 段とも描く
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="200" height="200" viewBox="0 0 200 200"><rect width="200" height="200" fill="white"/><marker id="A" markerUnits="userSpaceOnUse" overflow="visible" refX="0" refY="0" markerWidth="10" markerHeight="10" orient="0"><rect x="0" y="0" width="10" height="10" fill="#ff0000"/><path d="M 15 15 L 20 15" fill="none" marker-start="url(#B)"/></marker><marker id="B" markerUnits="userSpaceOnUse" overflow="visible" refX="0" refY="0" markerWidth="10" markerHeight="10" orient="0"><rect x="0" y="0" width="10" height="10" fill="#00ff00"/><path d="M 15 15 L 20 15" fill="none" marker-start="url(#C)"/></marker><marker id="C" markerUnits="userSpaceOnUse" overflow="visible" refX="0" refY="0" markerWidth="10" markerHeight="10" orient="0"><rect x="0" y="0" width="10" height="10" fill="#0000ff"/></marker><path d="M 5 5 L 10 5" fill="none" marker-start="url(#A)"/><path d="M 105 5 L 110 5" fill="none" marker-start="url(#B)"/></svg>"##,
            vec![
                ((10, 10), [255, 0, 0, 255]),
                ((25, 25), [0, 255, 0, 255]),
                ((40, 40), [0, 0, 255, 255]),
                ((110, 10), [0, 255, 0, 255]),
                ((125, 25), [0, 0, 255, 255]),
                ((140, 40), [255, 255, 255, 255]),
            ],
        ),
        // 互いに指す（A が先）：A の下に B、B の下は B だけ（文書の順に後ろ向きの B → A を切る。refs と同じ）
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="200" height="200" viewBox="0 0 200 200"><rect width="200" height="200" fill="white"/><marker id="A" markerUnits="userSpaceOnUse" overflow="visible" refX="0" refY="0" markerWidth="10" markerHeight="10" orient="0"><rect x="0" y="0" width="10" height="10" fill="#ff0000"/><path d="M 15 15 L 20 15" fill="none" marker-start="url(#B)"/></marker><marker id="B" markerUnits="userSpaceOnUse" overflow="visible" refX="0" refY="0" markerWidth="10" markerHeight="10" orient="0"><rect x="0" y="0" width="10" height="10" fill="#00ff00"/><path d="M 15 15 L 20 15" fill="none" marker-start="url(#A)"/></marker><path d="M 5 5 L 10 5" fill="none" marker-start="url(#A)"/><path d="M 105 5 L 110 5" fill="none" marker-start="url(#B)"/></svg>"##,
            vec![
                ((10, 10), [255, 0, 0, 255]),
                ((25, 25), [0, 255, 0, 255]),
                ((40, 40), [255, 255, 255, 255]),
                ((110, 10), [0, 255, 0, 255]),
                ((125, 25), [255, 255, 255, 255]),
            ],
        ),
        // 自分を指す：1 段
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="200" height="200" viewBox="0 0 200 200"><rect width="200" height="200" fill="white"/><marker id="A" markerUnits="userSpaceOnUse" overflow="visible" refX="0" refY="0" markerWidth="10" markerHeight="10" orient="0"><rect x="0" y="0" width="10" height="10" fill="#ff0000"/><path d="M 15 15 L 20 15" fill="none" marker-start="url(#A)"/></marker><path d="M 5 5 L 10 5" fill="none" marker-start="url(#A)"/></svg>"##,
            vec![((10, 10), [255, 0, 0, 255]), ((25, 25), [255, 255, 255, 255])],
        ),
        // 3 つの輪：C → A を切る
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="200" height="200" viewBox="0 0 200 200"><rect width="200" height="200" fill="white"/><marker id="A" markerUnits="userSpaceOnUse" overflow="visible" refX="0" refY="0" markerWidth="10" markerHeight="10" orient="0"><rect x="0" y="0" width="10" height="10" fill="#ff0000"/><path d="M 15 15 L 20 15" fill="none" marker-start="url(#B)"/></marker><marker id="B" markerUnits="userSpaceOnUse" overflow="visible" refX="0" refY="0" markerWidth="10" markerHeight="10" orient="0"><rect x="0" y="0" width="10" height="10" fill="#00ff00"/><path d="M 15 15 L 20 15" fill="none" marker-start="url(#C)"/></marker><marker id="C" markerUnits="userSpaceOnUse" overflow="visible" refX="0" refY="0" markerWidth="10" markerHeight="10" orient="0"><rect x="0" y="0" width="10" height="10" fill="#0000ff"/><path d="M 15 15 L 20 15" fill="none" marker-start="url(#A)"/></marker><path d="M 5 5 L 10 5" fill="none" marker-start="url(#A)"/><path d="M 105 5 L 110 5" fill="none" marker-start="url(#B)"/><path d="M 5 105 L 10 105" fill="none" marker-start="url(#C)"/></svg>"##,
            vec![
                ((10, 10), [255, 0, 0, 255]),
                ((25, 25), [0, 255, 0, 255]),
                ((40, 40), [0, 0, 255, 255]),
                ((55, 55), [255, 255, 255, 255]),
            ],
        ),
        // 文脈の塗りは外の文脈で順に解く（中の付けた要素の stroke が context-fill：外の fill の緑）
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200"><rect width="200" height="200" fill="white"/><marker id="B" markerUnits="userSpaceOnUse" overflow="visible" markerWidth="10" markerHeight="10" refX="0" refY="0"><rect x="0" y="0" width="10" height="10" fill="context-stroke" /></marker><marker id="A" markerUnits="userSpaceOnUse" overflow="visible" markerWidth="10" markerHeight="10" refX="0" refY="0" ><path d="M20 20 L40 20" fill="red" stroke="context-fill" marker-start="url(#B)"/></marker><path d="M50 50 L150 50" fill="green" stroke="blue" marker-start="url(#A)"/></svg>"##,
            vec![((75, 75), [0, 128, 0, 255])],
        ),
        // 外が currentColor なら最後に塗る要素（中身）の color（中の付けた要素の color でない）
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200"><rect width="200" height="200" fill="white"/><marker id="B" markerUnits="userSpaceOnUse" overflow="visible" markerWidth="10" markerHeight="10" refX="0" refY="0"><rect x="0" y="0" width="10" height="10" fill="context-stroke" /></marker><marker id="A" markerUnits="userSpaceOnUse" overflow="visible" markerWidth="10" markerHeight="10" refX="0" refY="0" ><path d="M20 20 L40 20" fill="red" stroke="context-fill" color="purple" marker-start="url(#B)"/></marker><path d="M50 50 L150 50" fill="currentColor" color="orange" stroke="blue" marker-start="url(#A)"/></svg>"##,
            vec![((75, 75), [0, 0, 0, 255])],
        ),
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200"><rect width="200" height="200" fill="white"/><marker id="B" markerUnits="userSpaceOnUse" overflow="visible" markerWidth="10" markerHeight="10" refX="0" refY="0"><rect x="0" y="0" width="10" height="10" fill="context-fill" /></marker><marker id="A" markerUnits="userSpaceOnUse" overflow="visible" markerWidth="10" markerHeight="10" refX="0" refY="0" ><path d="M20 20 L40 20" fill="context-stroke" stroke="none" marker-start="url(#B)"/></marker><path d="M50 50 L150 50" fill="green" stroke="blue" marker-start="url(#A)"/></svg>"##,
            vec![((75, 75), [0, 0, 255, 255])],
        ),
        // 外の marker の不透明度の群の中に中の marker
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200"><rect width="200" height="200" fill="white"/><marker id="B" markerUnits="userSpaceOnUse" overflow="visible" markerWidth="10" markerHeight="10" refX="0" refY="0"><rect x="0" y="0" width="10" height="10" fill="blue" /></marker><marker id="A" markerUnits="userSpaceOnUse" overflow="visible" markerWidth="10" markerHeight="10" refX="0" refY="0" opacity="0.5"><path d="M20 20 L40 20" fill="red" stroke="none" marker-start="url(#B)"/></marker><path d="M50 50 L150 50" fill="green" stroke="black" marker-start="url(#A)"/></svg>"##,
            vec![((75, 75), [126, 126, 255, 255])],
        ),
        // 中の marker の markerUnits=strokeWidth は中の付けた要素の stroke-width
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200"><rect width="200" height="200" fill="white"/><marker id="B" overflow="visible" markerWidth="10" markerHeight="10" refX="0" refY="0"><rect x="0" y="0" width="1" height="1" fill="blue"/></marker><marker id="A" markerUnits="userSpaceOnUse" overflow="visible" markerWidth="10" markerHeight="10" refX="0" refY="0" ><path d="M20 20 L40 20" fill="red" stroke="black" stroke-width="5" marker-start="url(#B)"/></marker><path d="M50 50 L150 50" fill="green" stroke="black" stroke-width="3" marker-start="url(#A)"/></svg>"##,
            vec![((72, 72), [0, 0, 255, 255]), ((78, 78), [255, 255, 255, 255])],
        ),
        // 描かない中の marker（strokeWidth の倍率 0）の文脈の側は外へ伝えない：外の文脈がグラデーションでも断らない
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200"><rect width="200" height="200" fill="#fff"/><linearGradient id="g"><stop offset="0" stop-color="red"/><stop offset="1" stop-color="blue"/></linearGradient><marker id="B" overflow="visible"><rect width="6" height="6" fill="context-stroke"/></marker><marker id="A" markerUnits="userSpaceOnUse" overflow="visible"><rect width="10" height="10" fill="lime"/><path d="M0 0L20 0" stroke="context-fill" stroke-width="0" marker-start="url(#B)"/></marker><path d="M40 40L160 40" fill="url(#g)" stroke="black" stroke-width="4" marker-start="url(#A)"/></svg>"##,
            vec![((45, 45), [0, 255, 0, 255])],
        ),
        // 表示の領域が空で切る（overflow が既定の hidden）中の marker は描かず、文脈の側も外へ伝えない（入れ子の marker の 3 回目・
        // 4 回目のレビュー）
        (
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200"><rect width="200" height="200" fill="#fff"/><linearGradient id="g"><stop offset="0" stop-color="red"/><stop offset="1" stop-color="blue"/></linearGradient><marker id="B" markerUnits="userSpaceOnUse" markerWidth="0"><rect width="6" height="6" fill="context-stroke"/></marker><marker id="A" markerUnits="userSpaceOnUse" overflow="visible"><rect width="10" height="10" fill="lime"/><path d="M0 0L20 0" stroke="context-fill" stroke-width="0" marker-start="url(#B)"/></marker><path d="M40 40L160 40" fill="url(#g)" stroke="black" stroke-width="4" marker-start="url(#A)"/></svg>"##,
            vec![((45, 45), [0, 255, 0, 255])],
        ),
    ] {
        let p = pixel_at(doc);
        for ((x, y), want) in pts {
            assert_eq!(p(x, y), want, "{doc} ({x}, {y})");
        }
    }
}

/// 入れ子の marker の見積もり ≥ 実際（倍率の頭 8 通りの描く段まで）：鎖・中身の mask・clip・不透明度・pattern の中・use の中・
/// 爆発する鎖（見積もりが断れば計画も同じに断る）。外の文脈がグラデーションなら、中の marker が外の文脈を使うときに断る。
#[test]
fn nested_marker_estimates_hold() {
    let h = r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="120">"##;
    let zig = |n: usize| {
        let mut d = String::from("M0 0");
        for i in 1..n {
            d.push_str(&format!(" L{} {}", i * 3, (i % 2) * 3));
        }
        d
    };
    let chain = |levels: usize, verts: usize| {
        let mut s = String::new();
        for l in 0..levels {
            let inner = if l + 1 < levels {
                format!(
                    r##"<path d="{}" fill="none" stroke="red" stroke-width="0.5" marker-mid="url(#k{})"/>"##,
                    zig(verts),
                    l + 1
                )
            } else {
                r##"<rect width="2" height="2" fill="blue"/>"##.to_string()
            };
            s.push_str(&format!(
                r##"<marker id="k{l}" markerUnits="userSpaceOnUse" overflow="visible" orient="auto" markerWidth="4" markerHeight="4">{inner}</marker>"##
            ));
        }
        s
    };
    let bodies = [
        format!(r##"{}<path d="{}" fill="none" stroke="black" marker-mid="url(#k0)"/>"##, chain(4, 6), zig(10)),
        r##"<mask id="mk"><rect width="5" height="5" fill="#888"/></mask><clipPath id="cp"><circle cx="2" cy="2" r="2"/></clipPath><marker id="b" markerUnits="userSpaceOnUse" overflow="visible" opacity="0.5" clip-path="url(#cp)"><rect width="4" height="4" fill="green" mask="url(#mk)"/></marker><marker id="a" markerUnits="userSpaceOnUse" overflow="visible"><g opacity="0.5"><path d="M0 0L10 0L10 10" stroke="red" marker-mid="url(#b)" marker-end="url(#b)"/></g></marker><path d="M10 10L60 10L60 60L110 60" stroke="black" marker-mid="url(#a)" marker-start="url(#a)"/>"##.to_string(),
        r##"<marker id="b" markerUnits="userSpaceOnUse"><rect width="3" height="3" fill="context-stroke"/></marker><marker id="a" markerUnits="userSpaceOnUse" overflow="visible"><path d="M0 0L8 0L8 8" stroke="context-fill" marker-mid="url(#b)"/></marker><pattern id="pp" width="40" height="40" patternUnits="userSpaceOnUse"><path d="M5 5L30 30L5 30z" fill="lime" stroke="red" marker-mid="url(#a)"/></pattern><rect width="120" height="120" fill="url(#pp)"/>"##.to_string(),
        r##"<marker id="b" markerUnits="userSpaceOnUse"><rect width="3" height="3" fill="blue"/></marker><path id="u" d="M0 0L6 0L6 6" stroke="red" marker-mid="url(#b)"/><marker id="a" markerUnits="userSpaceOnUse" overflow="visible"><use href="#u"/><use href="#u" x="3"/></marker><path d="M10 10L60 60L110 10" fill="none" stroke="black" marker-mid="url(#a)" marker-end="url(#a)"/>"##.to_string(),
        format!(r##"{}<path d="{}" fill="none" stroke="black" marker-mid="url(#k0)"/>"##, chain(8, 12), zig(40)),
    ];
    for (bi, body) in bodies.iter().enumerate() {
        let doc = format!("{h}{body}</svg>");
        assert!(build(&doc).is_ok(), "{body}");
        assert_eq!(crate::fuzzing::build_ops(doc.as_bytes()).check, crate::fuzzing::Check::Ok, "{body}");
        for hd in 0u8..8 {
            let mut data = vec![hd, 0, 0, 0];
            data.extend_from_slice(doc.as_bytes());
            let o = crate::fuzzing::render_ops(&data);
            assert_eq!(o.check, crate::fuzzing::Check::Ok, "{hd} {body}");
            // 爆発する鎖（最後）のほかは確かめの終わりまで届く（入れ子の marker の 2 回目のレビュー）
            if bi + 1 < bodies.len() {
                assert!(o.reached, "{hd} {body}");
            }
        }
    }
    // use の中身が受け継ぐ marker の輪（参照の段が切らない）：層の深さは型紙の深さの総和で抑える（入れ子の marker の 1 回目の
    // レビュー：覚えた深さを別の入り口で使い回して計画が見積もりの層の容量を超えた）
    let gs = |n: usize, inner: &str| {
        let mut x = String::new();
        for _ in 0..n {
            x.push_str(r##"<g opacity="0.9">"##);
        }
        x.push_str(inner);
        for _ in 0..n {
            x.push_str("</g>");
        }
        x
    };
    let m = |id: &str, fill: &str, inner: &str| {
        format!(
            r##"<marker id="{id}" markerUnits="userSpaceOnUse" overflow="visible" orient="0" opacity="0.9"><rect width="10" height="10" marker-start="none" fill="{fill}"/>{inner}</marker>"##
        )
    };
    let cyc = format!(
        r##"{h}<defs><path id="p" d="M15 15 L20 15" fill="none"/></defs>{}{}{}<path d="M5 5 L10 5" fill="none" marker-start="url(#A)"/>{}</svg>"##,
        m("A", "red", &gs(100, r##"<use href="#p" marker-start="url(#B)"/>"##)),
        m("B", "lime", r##"<use href="#p" marker-start="url(#A)"/>"##),
        m("X", "blue", &gs(101, r##"<path d="M15 15 L20 15" fill="none" marker-start="url(#B)"/>"##)),
        gs(102, r##"<path d="M5 105 L10 105" fill="none" marker-start="url(#X)"/>"##),
    );
    assert_eq!(crate::fuzzing::build_ops(cyc.as_bytes()).check, crate::fuzzing::Check::Ok);
    for hd in 0u8..8 {
        let mut data = vec![hd, 0, 0, 0];
        data.extend_from_slice(cyc.as_bytes());
        let o = crate::fuzzing::render_ops(&data);
        assert!(o.check == crate::fuzzing::Check::Ok && o.reached, "{hd} {:?}", o.check);
    }
    // 爆発する鎖は見積もりの段で断る
    let doc = format!("{h}{}</svg>", bodies[4]);
    let t = build(&doc).unwrap();
    let r = t.estimate(&crate::plan::RenderOptions::DEFAULT, &crate::cancel::Never);
    assert!(matches!(r, Err(Error::Limit(_))), "{r:?}");
    // 外の文脈がグラデーション：中の付けた要素が外の文脈を使えば断る（自分は線を描かなくても）。使わなければ描く
    let g = r##"<linearGradient id="g"><stop offset="0" stop-color="red"/></linearGradient><marker id="b" markerUnits="userSpaceOnUse"><rect width="3" height="3" fill="context-stroke"/></marker>"##;
    assert_eq!(
        not_yet(&format!(
            r##"{g}<marker id="a" markerUnits="userSpaceOnUse"><path d="M0 0L5 0" stroke="context-fill" stroke-width="0" marker-start="url(#b)"/></marker><path d="M10 10L50 10" fill="url(#g)" stroke="black" marker-start="url(#a)"/>"##
        )),
        Later::Gradient
    );
    assert!(build(&svg(&format!(
        r##"{g}<marker id="a" markerUnits="userSpaceOnUse"><path d="M0 0L5 0" stroke="red" marker-start="url(#b)"/></marker><path d="M10 10L50 10" fill="url(#g)" stroke="black" marker-start="url(#a)"/>"##
    )))
    .is_ok());
    // 中の marker が使わない側の外の文脈がグラデーションでも断らない（中の marker は中の付けた要素の fill の緑だけを使う。Chrome
    // と同じ。入れ子の marker の 1 回目のレビュー）
    let p = pixel_at(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200"><rect width="200" height="200" fill="white"/><linearGradient id="g"><stop offset="0" stop-color="red"/><stop offset="1" stop-color="blue"/></linearGradient><marker id="B" markerUnits="userSpaceOnUse" overflow="visible"><rect width="6" height="6" fill="context-fill"/></marker><marker id="A" markerUnits="userSpaceOnUse" overflow="visible"><path d="M0 0L20 0" fill="green" stroke="context-fill" stroke-width="0" marker-start="url(#B)"/></marker><path d="M40 40L160 40" fill="url(#g)" stroke="black" stroke-width="4" marker-start="url(#A)"/></svg>"##,
    );
    assert_eq!(p(42, 42), [0, 128, 0, 255]);
    // 型紙の中の non-scaling-stroke の付けた要素の strokeWidth の marker はまだ描かない（Chrome は marker の要素の置き場所の CTM
    // （defs と display: none の要素の transform を除く）· viewBox · 節の変形で割る：G。入れ子の marker の 3 回目のレビュー）
    for d in [
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200"><rect width="200" height="200" fill="#fff"/><marker id="B" overflow="visible" orient="0"><rect width="2" height="2" fill="blue"/></marker><marker id="A" markerUnits="userSpaceOnUse" viewBox="0 0 10 10" markerWidth="40" markerHeight="40" overflow="visible" orient="0"><path d="M1 1 L5 1" fill="none" stroke="none" stroke-width="2" vector-effect="non-scaling-stroke" marker-start="url(#B)"/></marker><path d="M20 20 L180 20" fill="none" stroke="#ccc" marker-start="url(#A)"/><g transform="translate(0 100) scale(0.5)"><path d="M40 40 L360 40" fill="none" stroke="#ccc" marker-start="url(#A)"/></g></svg>"##,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200"><rect width="200" height="200" fill="#fff"/><marker id="C" overflow="visible" orient="0"><rect width="2" height="2" fill="blue"/></marker><marker id="B" markerUnits="userSpaceOnUse" viewBox="0 0 10 10" markerWidth="30" markerHeight="30" overflow="visible" orient="0"><path d="M0 0 L5 0" fill="none" stroke="none" stroke-width="2" vector-effect="non-scaling-stroke" marker-start="url(#C)"/></marker><marker id="A" markerUnits="userSpaceOnUse" viewBox="0 0 10 10" markerWidth="20" markerHeight="20" overflow="visible" orient="0"><path d="M0 0 L5 0" fill="none" stroke="none" marker-start="url(#B)"/></marker><path d="M20 20 L180 20" fill="none" stroke="#ccc" marker-start="url(#A)"/></svg>"##,
    ] {
        match build(d) {
            Err(Error::Unsupported(u)) => assert_eq!(u.feature, Feature::NotYet(Later::Marker), "{d}"),
            r => panic!("{:?} {d}", r.map(|t| t.nodes.len())),
        }
    }
    // pattern の中身でも同じに断る。userSpaceOnUse の marker・太さ 0・描かない marker は断らない
    let pat = |attrs: &str, mk: &str| {
        format!(
            r##"<marker id="B" {mk}><rect width="2" height="2" fill="blue"/></marker><pattern id="p" width="100" height="100" patternUnits="userSpaceOnUse"><path d="M10 10 L50 10" stroke="none" vector-effect="non-scaling-stroke" marker-start="url(#B)" {attrs}/></pattern><rect width="100" height="100" fill="url(#p)"/>"##
        )
    };
    assert_eq!(not_yet(&pat(r##"stroke-width="4""##, "")), Later::Marker);
    for (attrs, mk) in [
        (r##"stroke-width="4""##, r##"markerUnits="userSpaceOnUse""##),
        (r##"stroke-width="0""##, ""),
        (r##"stroke-width="4""##, r##"markerHeight="0""##),
    ] {
        assert!(build(&svg(&pat(attrs, mk))).is_ok(), "{attrs} {mk}");
    }
}

/// C6 の 1 回目のレビュー：入れ子の svg の切り取りと図形の transform-box を Chrome と照らす。
#[test]
fn viewports_follow_chrome() {
    // 要素自身に効く clip-path があれば表示の領域で切らない
    let p = pixel_at(
        r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="200" height="200"><rect width="200" height="200" fill="#fff"/><clipPath id="c"><rect x="-10" y="-10" width="150" height="150"/></clipPath><svg x="20" y="20" width="60" height="60" clip-path="url(#c)"><rect x="-20" y="-20" width="200" height="200" fill="#08f"/></svg></svg>"##,
    );
    assert_eq!((p(120, 50), p(5, 50)), ([0, 136, 255, 255], [255, 255, 255, 255]));
    // 切り取りは中の混ぜ方を隔てない（下の赤と multiply して黒）
    assert_eq!(
        pixel_at(
            r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="100" height="100"><rect width="100" height="100" fill="red"/><svg width="100" height="100"><g ><rect width="100" height="100" fill="#00ff00" style="mix-blend-mode:multiply"/></g></svg></svg>"##
        )(50, 50),
        [0, 0, 0, 255]
    );
    // その svg の中で効果を作る子孫は、Chrome が外の表示の領域で切るのでまだ描かない
    assert_eq!(
        nyet_of(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="120"><defs><clipPath id="c"><rect x="-1000" y="-1000" width="3000" height="3000"/></clipPath><rect id="rr" x="-5" y="-5" width="70" height="70" fill="blue"/></defs><svg x="10" y="10" width="30" height="30" clip-path="url(#c)"><rect x="-5" y="-5" width="70" height="70" fill="blue" opacity=".5"/></svg></svg>"##
        ),
        Later::Viewport
    );
    // その svg の中で定めた clipPath・mask・pattern の中身は使う所で描くので、外の表示の領域に縛られない（中の効果も描く。
    // 照らしの c6/r1b の tpl で Chrome と同じ画素）
    let p = pixel_at(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><rect width="100" height="100" fill="#fff"/><clipPath id="c"><rect x="-100" y="-100" width="300" height="300"/></clipPath><svg x="10" y="10" width="30" height="30" clip-path="url(#c)"><clipPath id="d"><rect width="50" height="50" clip-path="url(#e)"/></clipPath><clipPath id="e"><rect width="25" height="100"/></clipPath><mask id="k"><rect width="100" height="100" fill="#fff" opacity=".5"/></mask><pattern id="p" width="10" height="10" patternUnits="userSpaceOnUse"><rect width="10" height="10" fill="#0f0" opacity=".5"/></pattern><rect x="5" y="5" width="10" height="10" fill="#f00"/></svg><rect width="100" height="100" fill="blue" clip-path="url(#d)" mask="url(#k)"/><rect x="60" y="60" width="30" height="30" fill="url(#p)"/></svg>"##,
    );
    assert_eq!(
        (p(5, 5), p(20, 20), p(30, 30), p(70, 70)),
        ([127, 127, 255, 255], [127, 0, 128, 255], [255, 255, 255, 255], [127, 255, 127, 255])
    );
    // 表示の領域の矩形があふれれば描かない
    assert_eq!(
        pixel_at(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><svg x="1e308" width="1e308" height="100" viewBox="0 0 1 100" preserveAspectRatio="none"><rect x="-1" width="0.5" height="50" fill="blue"/></svg></svg>"##
        )(10, 10)[3],
        0
    );
    // clipPath の直下の図形の transform-box は clipPath の座標系で解く（置き場所の変形を二重に掛けない）
    let p = pixel_at(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100" viewBox="0 0 50 50"><clipPath id="c"><rect x="10" y="10" width="20" height="20" style="transform-box:fill-box;transform-origin:center;transform:rotate(45deg)"/></clipPath><rect width="50" height="50" fill="blue" clip-path="url(#c)"/></svg>"##,
    );
    assert_eq!((p(50, 50), p(80, 80)), ([0, 0, 255, 255], [0, 0, 0, 0]));
    // clipPath 自身の fill-box の変形はまだ描かない（子は解けない親を受け継ぐ）
    assert_eq!(
        nyet_of(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><clipPath id="c" style="transform-box:fill-box;transform-origin:50% 50%;transform:rotate(45deg)"><rect x="20" y="20" width="40" height="40" style="transform-box:fill-box"/></clipPath><rect width="100" height="100" fill="blue" clip-path="url(#c)"/></svg>"##
        ),
        Later::TransformBox
    );
    // 線のある non-scaling-stroke の stroke-box はまだ描かない
    assert_eq!(
        nyet_of(&svg(
            r##"<rect x="10" y="10" width="20" height="10" stroke="black" stroke-width="4" vector-effect="non-scaling-stroke" style="transform-box:stroke-box;transform:translateX(100%)"/>"##
        )),
        Later::TransformBox
    );
    // marker の箱の切り取りも計算した overflow-x だけで決まる（visible hidden は切らず、hidden visible は切る。食い違う書き方は
    // まだ描かない）
    let mk = |style: &str| {
        format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><marker id="m" markerUnits="userSpaceOnUse" markerWidth="10" markerHeight="10" style="{style}"><rect width="30" height="30" fill="blue"/></marker><path d="M20 20L80 20" marker-start="url(#m)"/></svg>"##
        )
    };
    let p = pixel_at(&mk("overflow: visible hidden"));
    assert_eq!((p(25, 25), p(40, 40)), ([0, 0, 255, 255], [0, 0, 255, 255]));
    let p = pixel_at(&mk("overflow: hidden visible"));
    assert_eq!((p(25, 25), p(40, 40)), ([0, 0, 255, 255], [0, 0, 0, 0]));
    assert_eq!(nyet_of(&mk("overflow: visible; overflow-x: hidden")), Later::Viewport);
    // use の中の symbol は use の幅と高さの表示の領域で切り、overflow: visible なら切らない
    let sym = |o: &str| {
        pixel_at(&svg(&format!(
            r##"<symbol id="s" viewBox="0 0 10 10"{o}><rect width="20" height="20" fill="blue"/></symbol><use href="#s" x="10" y="10" width="20" height="20"/>"##
        )))
    };
    let p = sym("");
    assert_eq!((p(25, 25), p(35, 35)), ([0, 0, 255, 255], [0, 0, 0, 0]));
    let p = sym(r##" overflow="visible""##);
    assert_eq!((p(25, 25), p(35, 35)), ([0, 0, 255, 255], [0, 0, 255, 255]));
    // stroke-box は線の輪郭の外接矩形（太さ 4 で幅 24）で割合を解く：translateX(100%) で 24 ずれる（線は 32〜36 と 52〜56。
    // 塗りの箱の 20 なら 53 は外）
    let p = pixel_at(&svg(
        r##"<rect x="10" y="10" width="20" height="10" fill="blue" stroke="black" stroke-width="4" style="transform-box:stroke-box;transform:translateX(100%)"/>"##,
    ));
    assert_eq!(
        (p(33, 15), p(45, 15), p(53, 15), p(57, 15)),
        ([0, 0, 0, 255], [0, 0, 255, 255], [0, 0, 0, 255], [0, 0, 0, 0])
    );
}

/// C6 の 2 回目のレビュー：revert・inherit とまとめ・長い名前の組、use の中の svg・mask と pattern の中の入れ子の svg、
/// transform-box の図形の objectBoundingBox の clip-path を Chrome と照らす（照らしは scratchpad の c6/r2）。
#[test]
fn viewports_follow_chrome_round2() {
    let white = [255, 255, 255, 255];
    let blue = [0, 0, 255, 255];
    // revert は UA の規則の hidden を書いたのと同じ：1 つなら切り、もう一方と食い違えばまだ描かない（順に依らずに勝たせない）
    let nested = |style: &str| {
        svg(&format!(
            r##"<rect width="100" height="100" fill="#fff"/><svg x="10" y="10" width="40" height="40" style="{style}"><rect x="-5" y="-5" width="80" height="80" fill="blue"/></svg>"##
        ))
    };
    assert_eq!(pixel_at(&nested("overflow:revert"))(60, 60), white);
    assert_eq!(pixel_at(&nested("overflow-x:revert"))(60, 60), white);
    for style in ["overflow-x:visible;overflow:revert", "overflow:visible;overflow-x:revert"] {
        assert_eq!(nyet_of(&nested(style)), Later::Viewport, "{style}");
    }
    // marker の inherit は overflow-x の値だけ（overflow-y: inherit は見ない：UA の hidden で切る）。根の svg・overflow が visible の
    // 入れ子の svg の子の inherit は切らない
    let marker = |style: &str, wrap: bool| {
        let m = format!(
            r##"<marker id="m" markerUnits="userSpaceOnUse" markerWidth="10" markerHeight="10" style="{style}"><rect width="30" height="30" fill="blue"/></marker><path d="M20 20L80 20" marker-start="url(#m)"/>"##
        );
        let body = if wrap { format!(r##"<svg width="100" height="100" overflow="visible">{m}</svg>"##) } else { m };
        svg(&format!(r##"<rect width="100" height="100" fill="#fff"/>{body}"##))
    };
    assert_eq!(pixel_at(&marker("overflow-y: inherit", false))(40, 40), white);
    assert_eq!(pixel_at(&marker("overflow-x: inherit", false))(40, 40), blue);
    assert_eq!(pixel_at(&marker("overflow: inherit", true))(40, 40), blue);
    for style in [
        "overflow: hidden; overflow-x: inherit",
        "overflow: inherit; overflow-x: clip",
        "overflow-x:visible;overflow:revert",
    ] {
        assert_eq!(nyet_of(&marker(style, false)), Later::Viewport, "{style}");
    }
    // use の中の svg も use の幅と高さの表示の領域で切る
    let p = pixel_at(&svg(
        r##"<rect width="100" height="100" fill="#fff"/><defs><svg id="s" viewBox="0 0 10 10"><rect width="20" height="20" fill="blue"/></svg></defs><use href="#s" x="10" y="10" width="20" height="20"/>"##,
    ));
    assert_eq!((p(25, 25), p(35, 35)), (blue, white));
    // mask と pattern の中の入れ子の svg も切る
    let p = pixel_at(&svg(
        r##"<rect width="100" height="100" fill="#fff"/><mask id="k"><svg x="10" y="10" width="30" height="30"><rect width="100" height="100" fill="#fff"/></svg></mask><rect width="100" height="100" fill="red" mask="url(#k)"/><pattern id="p" width="40" height="40" patternUnits="userSpaceOnUse"><svg x="5" y="5" width="10" height="10"><rect width="40" height="40" fill="green"/></svg></pattern><rect x="50" y="50" width="40" height="40" fill="url(#p)"/>"##,
    ));
    assert_eq!(
        (p(5, 5), p(20, 20), p(52, 52), p(57, 57), p(62, 62)),
        (white, [255, 0, 0, 255], [0, 128, 0, 255], white, white)
    );
    // transform-box の図形の objectBoundingBox の clip-path は、図形の箱（変形の前）の左半分を回したもの（親の g の移動も掛ける）
    let p = pixel_at(&svg(
        r##"<rect width="100" height="100" fill="#fff"/><clipPath id="c" clipPathUnits="objectBoundingBox"><rect width=".5" height="1"/></clipPath><g transform="translate(10 10)"><rect x="10" y="10" width="40" height="20" fill="blue" clip-path="url(#c)" style="transform-box:fill-box;transform-origin:center;transform:rotate(90deg)"/></g>"##,
    ));
    assert_eq!((p(40, 25), p(40, 35), p(30, 30)), (blue, white, white));
}

/// C6 の 3 回目のレビュー：型紙にならない clipPath・mask を指す要素自身の効果、use の読めない width・height、大きさ 0 以下の
/// 切らない svg、決まらない親の marker の inherit を Chrome と照らす（照らしは scratchpad の review-c6-3 と c6/r3）。
#[test]
fn viewports_follow_chrome_round3() {
    let white = [255, 255, 255, 255];
    let blue = [0, 0, 255, 255];
    let wide = r##"<rect x="-50" y="-50" width="300" height="300" fill="blue"/>"##;
    // 自分の clip-path・mask の行き先が型紙にならなければ効かないので、表示の領域で切る
    for (defs, attr) in [
        (
            r##"<clipPath id="c" style="display:none"><rect width="100" height="100"/></clipPath>"##,
            "clip-path=\"url(#c)\"",
        ),
        (
            r##"<mask id="k" style="display:none"><rect width="120" height="120" fill="#fff"/></mask>"##,
            "mask=\"url(#k)\"",
        ),
        (r##"<foo><clipPath id="c"><rect width="100" height="100"/></clipPath></foo>"##, "clip-path=\"url(#c)\""),
        (
            r##"<rect width="0" height="0"><clipPath id="c"><rect width="100" height="100"/></clipPath></rect>"##,
            "clip-path=\"url(#c)\"",
        ),
    ] {
        let p = pixel_at(&svg(&format!(
            r##"<rect width="100" height="100" fill="#fff"/>{defs}<svg x="10" y="10" width="40" height="40" {attr}>{wide}</svg>"##
        )));
        assert_eq!((p(5, 5), p(20, 20), p(55, 55)), (white, blue, white), "{defs}");
    }
    let p = pixel_at(&svg(&format!(
        r##"<rect width="100" height="100" fill="#fff"/><defs><symbol id="s" clip-path="url(#c)">{wide}</symbol></defs><clipPath id="c" style="display:none"><rect width="100" height="100"/></clipPath><use href="#s" x="10" y="10" width="40" height="40"/>"##
    )));
    assert_eq!((p(5, 5), p(20, 20), p(55, 55)), (white, blue, white));
    // 効く clip-path なら切らない（前のまま。clip-path は svg の中の座標系で効くので (5, 5) は外）
    let p = pixel_at(&svg(&format!(
        r##"<rect width="100" height="100" fill="#fff"/><clipPath id="c"><rect width="100" height="100"/></clipPath><svg x="10" y="10" width="40" height="40" clip-path="url(#c)">{wide}</svg>"##
    )));
    assert_eq!((p(5, 5), p(55, 55)), (white, blue));
    // use に書いて読めない width・height は 0：切るなら描かない（参照先の大きさに落とさない）。切らない形はまだ描かない
    for (target, attrs) in [
        (r##"<symbol id="s" viewBox="0 0 20 20">"##, r##"width="auto" height="30""##),
        (r##"<symbol id="s" viewBox="0 0 20 20">"##, r##"width="abc" height="30""##),
        (r##"<symbol id="s" viewBox="0 0 20 20">"##, r##"width="20" height="1e999""##),
        (r##"<svg id="s" width="40" height="40">"##, r##"width="" height="30""##),
    ] {
        let close = if target.starts_with("<symbol") { "</symbol>" } else { "</svg>" };
        let p = pixel_at(&svg(&format!(
            r##"<rect width="100" height="100" fill="#fff"/><defs>{target}{wide}{close}</defs><use href="#s" x="10" y="10" {attrs}/>"##
        )));
        assert_eq!((p(15, 15), p(50, 30)), (white, white), "{target} {attrs}");
    }
    assert_eq!(
        nyet_of(&svg(&format!(
            r##"<defs><symbol id="s" viewBox="0 0 20 20" overflow="visible">{wide}</symbol></defs><use href="#s" x="10" y="10" width="auto" height="30"/>"##
        ))),
        Later::Viewport
    );
    // 大きさ 0 以下で切らない svg は viewBox の変形を使わずに描く（% の基準は正しい viewBox の大きさ、なければ 0 以上の大きさ）。
    // 正しくない viewBox なら描かない。切るなら描かない
    let zero = |attrs: &str| {
        pixel_at(&svg(&format!(
            r##"<rect width="100" height="100" fill="#fff"/><svg x="10" y="10" {attrs}><rect width="50%" height="50%" fill="blue"/><rect x="20" y="40" width="10" height="10" fill="red"/></svg>"##
        )))
    };
    let p = zero(r##"width="0" height="30" overflow="visible""##);
    assert_eq!((p(12, 12), p(35, 55)), (white, [255, 0, 0, 255]));
    let p = zero(r##"width="-5" height="30" viewBox="0 0 10 10" overflow="visible""##);
    assert_eq!((p(12, 12), p(17, 12), p(35, 55)), (blue, white, [255, 0, 0, 255]));
    assert_eq!(zero(r##"width="0" height="30" viewBox="0 0 0 10" overflow="visible""##)(35, 55), white);
    assert_eq!(zero(r##"width="0" height="30""##)(35, 55), white);
    let p = pixel_at(&svg(
        r##"<rect width="100" height="100" fill="#fff"/><defs><symbol id="s" viewBox="0 0 10 10" overflow="visible"><rect width="20" height="20" fill="blue"/></symbol></defs><use href="#s" x="10" y="10" width="0" height="30"/>"##,
    ));
    assert_eq!((p(25, 25), p(35, 35)), (blue, white));
    // 決まらない切り取りの親（描かない defs の中の svg：自分は断られない）の marker の inherit はまだ描かない。決まる親なら描く
    let defs = |inner: &str| {
        svg(&format!(
            r##"<rect width="100" height="100" fill="#fff"/><defs><svg {inner}><marker id="m" markerUnits="userSpaceOnUse" markerWidth="10" markerHeight="10" style="overflow:inherit"><rect width="30" height="30" fill="blue"/></marker></svg></defs><path d="M20 20L80 20" stroke="#000" marker-start="url(#m)"/>"##
        ))
    };
    for inner in [r##"overflow="inherit""##, r##"style="overflow:hidden;overflow-x:visible""##] {
        assert_eq!(nyet_of(&defs(inner)), Later::Viewport, "{inner}");
    }
    let p = pixel_at(&defs(r##"overflow="visible""##));
    assert_eq!((p(25, 25), p(40, 40)), (blue, blue));
    let p = pixel_at(&defs(""));
    assert_eq!((p(25, 25), p(40, 40)), (blue, white));
    // 大きさ 0 で切り、自分の clip-path・mask がある svg：効けば切らない形と同じに描き（x・y だけ動かす）、効かなければ何も描かない
    // （照らしの review-c6-5 の zv・t2・mi で Chrome と同じ。C6 の 5 回目のレビュー）
    let zclip = |defs: &str, attr: &str| {
        pixel_at(&svg(&format!(
            r##"<rect width="100" height="100" fill="#fff"/>{defs}<svg x="10" y="10" width="0" height="30" {attr}><rect width="20" height="20" fill="blue"/><rect x="20" y="40" width="10" height="10" fill="red"/></svg>"##
        )))
    };
    let live = r##"<clipPath id="c"><rect width="100" height="100"/></clipPath>"##;
    let p = zclip(live, r##"clip-path="url(#c)""##);
    assert_eq!((p(15, 15), p(35, 55)), (blue, [255, 0, 0, 255]));
    let p = zclip("", r##"style="clip-path:inset(-5px)""##);
    assert_eq!((p(15, 15), p(35, 55)), (blue, [255, 0, 0, 255]));
    for (defs, attr) in [
        ("", r##"clip-path="url(#nope)""##),
        (live, r##"mask="url(#c)""##),
        (
            r##"<clipPath id="c" style="display:none"><rect width="100" height="100"/></clipPath>"##,
            r##"clip-path="url(#c)""##,
        ),
    ] {
        let p = zclip(defs, attr);
        assert_eq!((p(15, 15), p(35, 55)), (white, white), "{attr}");
    }
    // pattern の中の同じ形と、中身が defs だけの大きさ 0 の入れ物（グラデーション・marker を定める）
    let p = pixel_at(&svg(
        r##"<rect width="100" height="100" fill="#fff"/><defs><pattern id="p" width="50" height="50" patternUnits="userSpaceOnUse"><clipPath id="c"><rect width="100" height="100"/></clipPath><svg x="10" y="10" width="0" height="30" clip-path="url(#c)"><rect width="20" height="20" fill="red"/></svg><rect width="5" height="5" fill="blue"/></pattern></defs><rect width="100" height="100" fill="url(#p)"/>"##,
    ));
    assert_eq!((p(15, 15), p(2, 2), p(65, 65)), ([255, 0, 0, 255], blue, [255, 0, 0, 255]));
    let p = pixel_at(&svg(&format!(
        r##"<rect width="100" height="100" fill="#fff"/>{live}<svg width="0" height="0" clip-path="url(#c)"><defs><linearGradient id="g"><stop stop-color="red"/></linearGradient></defs></svg><rect x="10" y="10" width="30" height="30" fill="url(#g)"/>"##
    )));
    assert_eq!((p(10, 10), p(60, 60)), ([255, 0, 0, 255], white));
    let p = pixel_at(&svg(&format!(
        r##"<rect width="100" height="100" fill="#fff"/>{live}<defs><svg width="0" height="0" clip-path="url(#c)"><marker id="m" markerUnits="userSpaceOnUse" markerWidth="10" markerHeight="10" style="overflow:inherit"><rect width="30" height="30" fill="blue"/></marker></svg></defs><path d="M20 20L80 20" stroke="#000" marker-start="url(#m)"/>"##
    )));
    assert_eq!((p(25, 25), p(40, 40)), (blue, white));
    // 自分の clip-path が効く svg・symbol の不透明度は α に畳む（中の切り取りの群は外す。照らしの review-c6-4/t1 で Chrome と同じ）。
    // 行き先が効かなければ切り取りが残り、畳まない
    let fold = |defs: &str, attr: &str| {
        pixel_at(&svg(&format!(
            r##"<rect width="100" height="100" fill="#fff"/>{defs}<svg x="10" y="10" width="40" height="40" {attr} opacity="0.5"><rect x="-50" y="-50" width="300" height="300" fill="#000"/></svg>"##
        )))(20, 20)
    };
    assert_eq!(
        fold(r##"<clipPath id="c"><rect width="100" height="100"/></clipPath>"##, r##"clip-path="url(#c)""##),
        [127, 127, 127, 255]
    );
    assert_eq!(fold("", r##"style="clip-path:inset(5px)""##), [127, 127, 127, 255]);
    assert_eq!(
        fold(
            r##"<clipPath id="c" style="display:none"><rect width="100" height="100"/></clipPath>"##,
            r##"clip-path="url(#c)""##
        ),
        [126, 126, 126, 255]
    );
    assert_eq!(fold("", ""), [126, 126, 126, 255]);
    // use の中の symbol の自分の clip-path も畳み、自分の mask は畳まない。外の g の不透明度は畳まない（中に層がある）
    let p = pixel_at(&svg(&format!(
        r##"<rect width="100" height="100" fill="#fff"/>{live}<defs><symbol id="s" clip-path="url(#c)" opacity="0.5"><rect x="-50" y="-50" width="300" height="300" fill="#000"/></symbol></defs><use href="#s" x="10" y="10" width="40" height="40"/>"##
    )));
    assert_eq!(p(20, 20), [127, 127, 127, 255]);
    assert_eq!(
        fold(r##"<mask id="k"><rect width="100" height="100" fill="#fff"/></mask>"##, r##"mask="url(#k)""##),
        [126, 126, 126, 255]
    );
    let p = pixel_at(&svg(&format!(
        r##"<rect width="100" height="100" fill="#fff"/>{live}<g opacity="0.5"><svg x="10" y="10" width="40" height="40" clip-path="url(#c)" opacity="0.5"><rect x="-50" y="-50" width="300" height="300" fill="#000"/></svg></g>"##
    )));
    assert_eq!(p(20, 20), [191, 191, 191, 255]);
}

/// C6 の 2 回目のレビュー：transform-box の宣言が 1 つあっても、自分の変形の指定のない図形の木を作る見積もりを膨らませない
/// （fill-box は線の箱を数えない）。
#[test]
fn transform_box_does_not_inflate_estimates() {
    let paths =
        "<path d=\"M0 0C10 20 30 40 50 60C70 80 90 10 20 30C40 50 60 70 80 90\" stroke=\"#000\"/>".repeat(2_000);
    let work = |extra: &str| {
        let doc = svg(&format!("{paths}{extra}"));
        let d = crate::doc::parse(doc.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
        d.estimate_build(&crate::Resources::NONE, &Never).unwrap().work
    };
    let base = work("");
    let fill = work(r##"<rect width="1" height="1" fill="none" style="transform-box:fill-box"/>"##);
    let stroke =
        work(r##"<rect width="1" height="1" fill="none" style="transform-box:stroke-box;transform:rotate(1deg)"/>"##);
    assert!(fill <= base + base / 50, "{fill} {base}");
    assert!(stroke <= base + base / 50, "{stroke} {base}");
    // 変形の指定のある図形は数える（見積もり ≥ 実際は fuzzing の確かめ）
    let moved = paths.replace("stroke=", "style=\"transform-box:stroke-box;transform:rotate(10deg)\" stroke=");
    let doc = svg(&moved);
    let d = crate::doc::parse(doc.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
    assert!(d.estimate_build(&crate::Resources::NONE, &Never).unwrap().work > base, "{base}");
    build(&doc).unwrap();
}

/// C6 の 1 回目のレビュー：表示の領域の切り取りと transform-box の文書で、範囲の描画が全体の切り出しと同じで、見積もり ≥ 実際
/// （`fuzzing::render_ops` の確かめ。倍率と範囲を変える）。
#[test]
fn viewports_pass_render_checks() {
    let docs = [
        r##"<svg x="10" y="10" width="50" height="40" viewBox="0 0 10 10" preserveAspectRatio="xMidYMid slice"><circle cx="5" cy="5" r="8" fill="#08f"/><svg x="2" y="2" width="5" height="5"><rect x="-3" y="-3" width="20" height="20" fill="#f80" opacity=".6"/></svg></svg>"##,
        r##"<symbol id="s" viewBox="0 0 10 10"><rect x="-5" y="-5" width="20" height="20" fill="red" style="mix-blend-mode:multiply"/></symbol><rect width="100" height="100" fill="#0f0"/><use href="#s" x="15" y="15" width="30" height="30" transform="rotate(20 30 30)"/><use href="#s" x="55" y="55" width="30" height="20" opacity=".5"/>"##,
        r##"<clipPath id="c"><rect x="5" y="5" width="60" height="60" style="transform-box:fill-box;transform-origin:center;transform:rotate(30deg)"/></clipPath><svg x="20" y="20" width="60" height="60" clip-path="url(#c)"><rect x="-20" y="-20" width="200" height="200" fill="#08f"/></svg><rect x="10" y="70" width="30" height="10" stroke="#000" stroke-width="3" fill="#f0f" style="transform-box:stroke-box;transform-origin:50% 50%;transform:rotate(15deg) translate(10%, 0)"/>"##,
    ];
    // 規則の transform-box と属性の transform・transform: inherit の図形（木を作る段の見積もりが要素ごとの変形の指定で数える。
    // C6 の 2 回目のレビュー）
    let moved = r##"<style>path,rect{transform-box:stroke-box;transform-origin:50% 50%}</style><path transform="rotate(20)" d="M10 10C30 0 60 40 80 20Q90 60 40 90" stroke="#000" stroke-width="6" fill="#0af"/><g transform="rotate(5)"><rect x="20" y="20" width="30" height="20" stroke="#f00" stroke-width="3" style="transform:inherit;scale:1.2"/></g>"##;
    // 行き先の効かない clip-path の svg（表示の領域で切る）と、大きさ 0 の切らない svg（C6 の 3 回目のレビュー）
    let dead = r##"<clipPath id="c" style="display:none"><rect width="100" height="100"/></clipPath><svg x="10" y="10" width="40" height="40" clip-path="url(#c)"><rect x="-50" y="-50" width="300" height="300" fill="#08f"/><circle cx="20" cy="20" r="30" fill="#f80"/></svg><svg x="60" y="60" width="0" height="20" viewBox="0 0 10 10" overflow="visible"><rect width="50%" height="20" fill="#0a0"/></svg><clipPath id="z"><rect x="-5" y="-5" width="30" height="30"/></clipPath><svg x="70" y="10" width="0" height="30" clip-path="url(#z)"><rect width="20" height="20" fill="#f0f"/></svg><svg x="70" y="50" width="0" height="30" clip-path="url(#nope)"><rect width="20" height="20" fill="#f0f"/></svg>"##;
    let mut reached = 0;
    for doc in docs.iter().copied().chain([moved, dead]) {
        for head in [[0u8, 0, 0, 0], [1, 1, 2, 3], [2, 5, 7, 1], [3, 2, 0, 9], [8, 40, 40, 0]] {
            let mut data = head.to_vec();
            data.extend_from_slice(svg(doc).as_bytes());
            let out = crate::fuzzing::render_ops(&data);
            assert_eq!(out.check, crate::fuzzing::Check::Ok, "{doc} {head:?}");
            reached += usize::from(out.reached);
        }
    }
    assert!(reached >= 25, "{reached}");
}

fn nyet_of(doc: &str) -> Later {
    match build(doc) {
        Err(Error::Unsupported(u)) => match u.feature {
            Feature::NotYet(l) => l,
            f => panic!("{f:?}"),
        },
        r => panic!("{:?}", r.map(|t| t.nodes.len())),
    }
}

/// 読んで木を作る（見積もり ≥ 実際も確かめる。M4 の単位 C）。
fn build_checked(src: &str) -> Tree {
    let d = crate::doc::parse(src.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
    let head = src.get(..src.len().min(300)).unwrap_or(src);
    let e = d
        .estimate_build_watch(&crate::Resources::NONE, &Never, &mut Watch::default())
        .unwrap_or_else(|e| panic!("{e:?}: {head}"));
    let b = crate::budget::Budget::new(crate::error::Stage::Build, u64::MAX, u64::MAX, &Never);
    let t = super::build_tree(&d, &crate::Resources::NONE, &b).unwrap_or_else(|e| panic!("{e:?}: {head}"));
    let w = Watch::of(&b);
    assert!(w.work <= e.work, "手間の見積もり {} < 実際 {}: {src}", e.work, w.work);
    assert!(w.peak <= e.peak_bytes, "確保の見積もり {} < 実際 {}: {src}", e.peak_bytes, w.peak);
    assert!(w.max_spend < crate::budget::CANCEL_INTERVAL);
    assert!(!w.over_released);
    assert!(t.held_bytes() <= e.result_bytes, "結果の見積もり {} < 実際 {}", e.result_bytes, t.held_bytes());
    t
}

/// 群の filter の効果：(型紙の種類（要素 0・CSS 1）, 型紙のプリミティブの数) の並び。
fn group_filters(t: &Tree, gi: usize) -> Vec<(u8, u32)> {
    let g = t.groups.as_slice()[gi];
    (g.filters[0]..g.filters[0] + g.filters[1])
        .map(|k| {
            let e = t.effects.as_slice()[k as usize];
            assert_eq!(e.kind, crate::tree::TEMPLATE_FILTER);
            let d = t.filters.as_slice()[e.template as usize];
            (d.kind, d.prims[1])
        })
        .collect()
}

const FS: &str = "<filter id=\"f\"><feOffset dx=\"1\"/></filter><filter id=\"e\"/><filter id=\"u\"><banana/></filter>";

/// M4 の単位 C：filter の並びの解き方（Chrome の照らし）。url ただ 1 つは引ければ中身がなくても使い、引けなければ filter
/// なし。ほかは引けない url とプリミティブのない filter を飛ばし、CSS の関数の続きは 1 つの型紙にする。
#[test]
fn filter_lists_resolve() {
    let one = |v: &str| {
        let t = build_checked(&svg(&format!(
            "{FS}<rect id=\"r\"/><rect width=\"10\" height=\"10\" style=\"filter: {v}\"/>"
        )));
        if t.groups.is_empty() { None } else { Some(group_filters(&t, 0)) }
    };
    assert_eq!(one("url(#f)"), Some(vec![(0, 1)]));
    // 中身のない filter・知らない子だけの filter は透明に描く（D2）
    assert_eq!(one("url(#e)"), Some(vec![(0, 0)]));
    assert_eq!(one("url(#u)"), Some(vec![(0, 0)]));
    // 引けない（ない・filter でない・外の文書）：filter なし（隔てだけの群は、混ぜ方がなければ消す）
    for v in ["url(#none)", "url(#r)", "url(x.svg#f)", "url(#none) url(#none2)", "url(#e) url(#e)"] {
        assert_eq!(one(v), None, "{v}");
    }
    assert_eq!(one("url(#none) url(#f)"), Some(vec![(0, 1)]));
    assert_eq!(one("url(#e) url(#f) url(#u)"), Some(vec![(0, 1)]));
    assert_eq!(one("url(#e) invert(1)"), Some(vec![(1, 1)]));
    // CSS の関数の続きは 1 つの型紙（飛ばした url は続きを切らない）
    assert_eq!(one("blur(1px) invert(1) url(#f) opacity(0.5)"), Some(vec![(1, 2), (0, 1), (1, 1)]));
    assert_eq!(one("blur(1px) url(#none) invert(1)"), Some(vec![(1, 2)]));
}

/// M4 の単位 C：filter の群（中身がなくても残す・不透明度を α に畳まない・none でない値は隔てる・clipPath の中身と箱を
/// 作らない要素では使わない）と効果の箱・変形・表示の領域。
#[test]
fn filter_groups_and_effects() {
    let t = build_checked(&svg(&format!(
        "{FS}<g transform=\"translate(5 6)\" filter=\"url(#f)\"><rect x=\"1\" y=\"2\" width=\"10\" height=\"20\"/></g>"
    )));
    assert_eq!(t.groups.len(), 1);
    let g = t.groups.as_slice()[0];
    assert!(g.layered());
    let e = t.effects.as_slice()[g.filters[0] as usize];
    assert_eq!((e.bbox.x0, e.bbox.y0, e.bbox.x1, e.bbox.y1), (1.0, 2.0, 11.0, 22.0));
    assert_eq!((e.transform.e, e.transform.f), (5.0, 6.0));
    assert_eq!((e.mode, e.vp), (1, [100.0, 100.0]));
    // 中身のない群も残し、外の群も残す
    let t = build_checked(&svg(&format!("{FS}<g opacity=\"0.5\"><g filter=\"url(#f)\"/></g>")));
    assert_eq!(t.groups.len(), 2);
    assert_eq!(group_filters(&t, 1), vec![(0, 1)]);
    // 中身の節のない filter の群は、描かない節を 1 つ持つ（入れ子を範囲で表す。M4 の単位 D2）
    let g1 = t.groups.as_slice()[1];
    assert_eq!(g1.end, g1.first + 1);
    let n = t.nodes.as_slice()[g1.first as usize];
    assert_eq!((n.flags, n.bounds.is_empty()), (0, true));
    // 不透明度を α に畳まない
    let t = build_checked(&svg(&format!("{FS}<rect width=\"10\" height=\"10\" opacity=\"0.5\" filter=\"url(#f)\"/>")));
    assert_eq!(t.groups.as_slice()[0].opacity, 0.5);
    assert_eq!(t.nodes.as_slice()[0].fill[3], 1.0);
    // 引けない filter は、部分木に混ぜ方があれば隔てる
    let blend = "<rect width=\"10\" height=\"10\" style=\"mix-blend-mode: multiply\"/>";
    let t = build_checked(&svg(&format!("{FS}<g filter=\"url(#none)\">{blend}</g>")));
    let g = t.groups.as_slice()[0];
    assert_eq!((g.isolate, g.filters[1]), (1, 0));
    // clipPath の中身と display: contents では使わない（隔てもしない）
    let t = build_checked(&svg(&format!(
        "{FS}<clipPath id=\"c\"><rect width=\"10\" height=\"10\" filter=\"url(#f)\"/></clipPath><rect width=\"10\" height=\"10\" clip-path=\"url(#c)\"/><g style=\"display: contents\" filter=\"url(#f)\">{blend}</g>"
    )));
    assert!(t.groups.as_slice().iter().all(|g| g.filters[1] == 0));
    assert!(t.groups.as_slice().iter().all(|g| g.isolate == 0));
    // marker の要素の filter は marker の群（型紙の中）に、pattern の要素の filter は使わない（ADR-198 (4)(m)）
    let t = build_checked(&svg(&format!(
        "{FS}<marker id=\"m\" filter=\"url(#f)\"><rect width=\"3\" height=\"3\"/></marker><path d=\"M10 10 L50 10\" stroke=\"black\" marker-start=\"url(#m)\"/>"
    )));
    let marked: Vec<_> = t.groups.as_slice().iter().filter(|g| g.filters[1] > 0).collect();
    assert_eq!(marked.len(), 1);
    assert_eq!(t.templates.as_slice()[marked[0].owner as usize - 1].kind, crate::tree::TEMPLATE_MARKER);
    let t = build_checked(&svg(&format!(
        "{FS}<pattern id=\"p\" width=\"5\" height=\"5\" patternUnits=\"userSpaceOnUse\" filter=\"url(#f)\"><rect width=\"3\" height=\"3\"/></pattern><rect width=\"10\" height=\"10\" fill=\"url(#p)\"/>"
    )));
    assert!(t.groups.as_slice().iter().all(|g| g.filters[1] == 0));
}

/// M4 の単位 C：CSS の関数の長さは宣言した要素の文字の大きさで（`inherit` は宣言の場所の値）、drop-shadow の currentColor は
/// 使う要素の color で解く。
#[test]
fn filter_css_context() {
    let t = build_checked(&svg(
        "<g style=\"font-size: 10px; color: red; filter: drop-shadow(1em 2px 1em)\"><g style=\"font-size: 20px; color: blue; filter: inherit\"><rect width=\"10\" height=\"10\"/></g></g>",
    ));
    for (gi, rgb) in [(0usize, [255.0, 0.0, 0.0]), (1, [0.0, 0.0, 255.0])] {
        let g = t.groups.as_slice()[gi];
        let e = t.effects.as_slice()[g.filters[0] as usize];
        let d = t.filters.as_slice()[e.template as usize];
        let p = t.prims.as_slice()[d.prims[0] as usize];
        assert_eq!(p.kind, crate::tree::filter::P_DROP_SHADOW);
        let nums = &t.prim_nums.as_slice()[p.nums[0] as usize..(p.nums[0] + p.nums[1]) as usize];
        assert_eq!(nums, &[10.0, 2.0, 10.0, 10.0]);
        assert_eq!(&p.color[..3], &rgb);
    }
}

/// filter は、プリミティブのどの種類も CSS の関数も描き、断らない（M4 の単位 D2〜E2）。引けない filter・プリミティブのない filter
/// も断らず、参照の輪は辺を取り除いて警告する。
#[test]
fn filters_are_not_refused() {
    let all: String =
        crate::tree::filter::PRIMS.iter().map(|(n, _)| format!("<{}/>", String::from_utf8_lossy(n))).collect();
    for el in ["<rect width=\"5\" height=\"5\" filter=\"url(#a)\"/>", "<svg filter=\"url(#a)\"/>"] {
        assert!(build(&svg(&format!("<filter id=\"a\">{all}</filter>{el}"))).is_ok(), "{el}");
    }
    assert!(shadows("<rect width=\"5\" height=\"5\" style=\"filter: drop-shadow(1px 1px)\"/>"));
    let drawn =
        "<filter id=\"d\"><feComposite in2=\"SourceAlpha\"/><feBlend mode=\"hue\"/><feTile/><feDropShadow/></filter>";
    assert!(build(&svg(&format!("{drawn}<rect width=\"5\" height=\"5\" filter=\"url(#d)\"/>"))).is_ok());
    let colors = "<filter id=\"c\"><feColorMatrix type=\"saturate\" values=\"0\"/><feComponentTransfer/></filter>";
    assert!(build(&svg(&format!("{colors}<rect width=\"5\" height=\"5\" filter=\"url(#c) invert(1)\"/>"))).is_ok());
    for el in ["<rect width=\"5\" height=\"5\" filter=\"url(#e)\"/>", "<svg filter=\"url(#f)\"/>"] {
        assert!(build(&svg(&format!("{FS}{el}"))).is_ok(), "{el}");
    }
    for v in ["url(#none)", "url(#e) url(#u)", "url(x.svg#f)"] {
        assert!(build(&svg(&format!("{FS}<rect width=\"5\" height=\"5\" style=\"filter: {v}\"/>"))).is_ok(), "{v}");
    }
    // clipPath の子の filter は使わない
    assert!(
        build(&svg(&format!(
            "{FS}<clipPath id=\"c\"><rect width=\"5\" height=\"5\" filter=\"url(#f)\"/></clipPath><rect width=\"5\" height=\"5\" clip-path=\"url(#c)\"/>"
        )))
        .is_ok()
    );
    // 使われない pattern の中身は断らない
    assert!(
        build(&svg(&format!(
            "{FS}<pattern id=\"p\" width=\"5\" height=\"5\"><rect width=\"5\" height=\"5\" filter=\"url(#f)\"/></pattern>"
        )))
        .is_ok()
    );
    // feImage を通る輪（ADR-197 (2)：M4 は今の参照の段の切り方。M4 の単位 C2）：輪の中の、要素から filter の並びへの辺はいつも
    // 取り除く（並びの url を引けないものにする。url だけなら filter なしで描き、警告。関数は残るので断る）。feImage から後ろ向きの
    // 辺（filter が後ろ）も取り除き、その filter を輪の外から使う要素では feImage が参照先なし（透明）になる
    let f = "<filter id=\"g\"><feImage href=\"#r\"/></filter>";
    let r = "<rect id=\"r\" width=\"5\" height=\"5\" filter=\"url(#g)\"/>";
    let r2 = "<rect id=\"r\" width=\"5\" height=\"5\" filter=\"url(#g) drop-shadow(1 1)\"/>";
    let s = "<rect id=\"s\" width=\"5\" height=\"5\" filter=\"url(#g)\"/>";
    for doc in [format!("{f}{r}"), format!("{r}{f}")] {
        let t = build(&svg(&doc)).unwrap();
        assert_eq!(t.nodes.len(), 1, "{doc}");
        assert!(t.report().warnings().any(|w| w.kind == crate::report::WarningKind::ReferenceCycle), "{doc}");
    }
    // 輪の外の s は feImage の filter を描く（M4 の単位 E1c）
    for doc in [format!("{f}{r}{s}"), format!("{r}{f}{s}")] {
        assert!(build(&svg(&doc)).is_ok(), "{doc}");
    }
    // 輪の中の要素に残る関数（drop-shadow()）は描く（M4 の単位 E1b）
    for doc in [format!("{f}{r2}"), format!("{r2}{f}")] {
        assert!(build(&svg(&doc)).is_ok(), "{doc}");
    }
    // 輪の中の要素には関数だけが残る
    for doc in [format!("{f}{r2}"), format!("{r2}{f}")] {
        let t = build_checked(&svg(&doc));
        let gi = t.groups.as_slice().iter().position(|g| g.filters[1] > 0).expect("filter の群");
        assert_eq!(group_filters(&t, gi).len(), 1, "{doc}");
    }
    // 輪の外の s：feImage の辺が前向き（filter が前）なら r を型紙にし、後ろ向きなら参照先なし
    let t = build_checked(&svg(&format!("{f}{r}{s}")));
    let p = t.prims.as_slice().iter().find(|p| p.kind == crate::tree::filter::P_IMAGE).expect("feImage");
    assert_ne!(p.image, crate::xml::NONE);
    let tm = t.templates.as_slice()[p.image as usize];
    assert_eq!(tm.kind, crate::tree::TEMPLATE_IMAGE);
    assert_eq!(tm.end - tm.first, 1);
    let t = build_checked(&svg(&format!("{r}{f}{s}")));
    let p = t.prims.as_slice().iter().find(|p| p.kind == crate::tree::filter::P_IMAGE).expect("feImage");
    assert_eq!((p.href, p.image), (crate::xml::NONE, crate::xml::NONE));
}

/// M4 の単位 C の 1 回目のレビュー：use の影の木で受け継ぐ filter（要素から filter への辺がない）も引き、入れ子の svg・symbol の
/// 表示の領域は、自分の filter の並びに引けた url か blur()・drop-shadow() があれば切らず（色だけの関数では切る）、その中の
/// filter を持つ子孫（引けなくても）はまだ描かない（Chrome の照らし）。
#[test]
fn filter_round1_fixes() {
    let f = "<filter id=\"f\"><feOffset dx=\"5\"/></filter>";
    // use の影の木の `inherit`：use の filter と、受け継いだ rect の filter の 2 つ
    for body in [
        "<defs><g id=\"g0\"><rect id=\"r\" width=\"5\" height=\"5\" filter=\"inherit\"/></g></defs><use href=\"#r\" filter=\"url(#f)\"/>",
        "<defs><g id=\"g0\" filter=\"inherit\"><rect width=\"5\" height=\"5\"/></g></defs><use href=\"#g0\" filter=\"url(#f)\"/>",
    ] {
        let t = build_checked(&svg(&format!("{f}{body}")));
        let n = t.groups.as_slice().iter().filter(|g| g.filters[1] > 0).count();
        assert_eq!(n, 2, "{body}");
    }
    // 表示の領域の切り取り（形の clip の効果を指す群）があるか（2 つ以上の並びの url は、切り取りを譲る形で開いて閉じるときに
    // 外す：効果は表に残り、群が指さなくなる。M4 の単位 E1d。ADR-210 (3)(d)）
    let clipped = |style: &str| {
        let t = build_checked(&svg(&format!(
            "{f}<svg width=\"5\" height=\"5\" style=\"{style}\"><rect width=\"9\" height=\"9\"/></svg>"
        )));
        let es = t.effects.as_slice();
        t.groups
            .as_slice()
            .iter()
            .any(|g| es.get(g.clip as usize).is_some_and(|e| e.kind == crate::tree::TEMPLATE_SHAPE))
    };
    for style in ["filter: url(#f)", "filter: blur(0)", "filter: drop-shadow(0 0 red)", "filter: opacity(1) url(#f)"] {
        assert!(!clipped(style), "{style}");
    }
    for style in
        ["filter: opacity(1)", "filter: hue-rotate(0deg)", "filter: url(#none)", "filter: url(#none) invert(0)"]
    {
        assert!(clipped(style), "{style}");
    }
    // 切らない入れ子の svg の中の filter を持つ子孫（引けない url も）はまだ描かない（G）
    for (outer, inner) in [
        ("clip-path=\"url(#c)\"", "filter=\"url(#none)\""),
        ("clip-path=\"url(#c)\"", "style=\"filter: opacity(1)\""),
        ("filter=\"url(#f)\"", "filter=\"url(#f)\""),
    ] {
        let src = format!(
            "{f}<clipPath id=\"c\"><rect width=\"9\" height=\"9\"/></clipPath><svg width=\"5\" height=\"5\" {outer}><rect width=\"9\" height=\"9\" {inner}/></svg>"
        );
        assert_eq!(not_yet(&src), Later::Viewport, "{outer} {inner}");
    }
    // 長い並びの宣言が 1 つあっても、ほかの要素の見積もりは自分の並びの長さで数える（既定の上限で断らない）
    let long = "url(#f) ".repeat(250);
    let many = "<rect width=\"5\" height=\"5\" filter=\"url(#f)\"/>".repeat(20000);
    let src = svg(&format!("{f}<rect width=\"5\" height=\"5\" style=\"filter: {long}\"/>{many}"));
    let d = crate::doc::parse(src.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
    let e = d.estimate_build(&crate::Resources::NONE, &Never).unwrap();
    // 前は並びの最大の長さを要素ごとに掛けて 29G の手間（既定の上限 2³¹ で断る）。今は 2.7 億・1.8 億バイト（実際は 2,600 万・3,000 万）
    assert!(e.work < 1 << 29 && e.peak_bytes < 256 << 20, "{} {}", e.work, e.peak_bytes);
    build_checked(&src);
}

/// M4 の単位 C：filter の敵対的な文書でも、見積もり ≥ 実際（手間・確保・結果）。
#[test]
fn filter_estimates_hold() {
    let mut docs = Vec::new();
    // 長い並び（url と関数）と、それを use で展開したもの
    let mut list = String::new();
    for i in 0..400 {
        list.push_str(if i % 2 == 0 { "url(#f) url(#e) " } else { "blur(1px) invert(0.5) drop-shadow(1em 2px) " });
    }
    docs.push(svg(&format!("{FS}<rect width=\"5\" height=\"5\" style=\"filter: {list}\"/>")));
    docs.push(svg(&format!(
        "{FS}<defs><g id=\"a\" style=\"filter: {list}\"><rect width=\"5\" height=\"5\"/></g></defs>{}",
        "<use href=\"#a\"/>".repeat(40)
    )));
    // 多くのプリミティブと、長い result と in の名前
    let long = "n".repeat(200);
    let mut prims = String::new();
    for i in 0..1000 {
        prims.push_str(&format!("<feOffset result=\"{long}{}\" in=\"{long}{}\"/>", i % 7, (i + 3) % 7));
    }
    docs.push(svg(&format!("<filter id=\"p\">{prims}</filter><rect width=\"5\" height=\"5\" filter=\"url(#p)\"/>")));
    // feMerge の多くの子・転送の関数・光源・長い数の並び・壊れた並び
    let nodes = "<feMergeNode in=\"SourceAlpha\"/>text".repeat(2000);
    let table = "0.5 ".repeat(5000);
    let kernel = "1,".repeat(5000);
    docs.push(svg(&format!(
        "<filter id=\"m\" x=\"1em\" width=\"50%\"><feMerge>{nodes}</feMerge><feComponentTransfer><feFuncR type=\"table\" tableValues=\"{table}\"/><feFuncR tableValues=\"{table}\"/><feFuncA type=\"discrete\" tableValues=\"{table}x\"/></feComponentTransfer><feConvolveMatrix order=\"70\" kernelMatrix=\"{kernel}\"/><feColorMatrix values=\"{table}\"/><feDiffuseLighting><fePointLight x=\"1\"/><feSpotLight/></feDiffuseLighting></filter><rect width=\"5\" height=\"5\" filter=\"url(#m)\"/>"
    )));
    // 多くの filter の要素と参照
    let mut many = String::new();
    for i in 0..1000 {
        many.push_str(&format!(
            "<filter id=\"q{i}\"><feFlood/><feOffset/></filter><rect width=\"5\" height=\"5\" filter=\"url(#q{i})\"/>"
        ));
    }
    docs.push(svg(&many));
    // 深い入れ子の中の filter と、描かない所の filter（文書をたどる積み上げ）
    docs.push(svg(&format!(
        "{}{FS}{}<rect><filter id=\"t\"><feOffset/></filter></rect><desc><filter id=\"t2\"><feOffset/></filter></desc><rect width=\"5\" height=\"5\" filter=\"url(#f) url(#t) url(#t2)\"/>",
        "<g>".repeat(150),
        "</g>".repeat(150)
    )));
    for d in &docs {
        build_checked(d);
    }
}

/// M4 の単位 C：ファズの filter の種は、作り終え、見積もり ≥ 実際で、filter の群を持つ。
#[test]
fn filter_fuzz_seeds_build() {
    for src in [
        include_str!("../../../../../fuzz/seeds/tree/filter-lists"),
        include_str!("../../../../../fuzz/seeds/tree/filter-primitives"),
        include_str!("../../../../../fuzz/seeds/tree/filter-feimage-cycle"),
        include_str!("../../../../../fuzz/seeds/tree/filter-feimage-targets"),
    ] {
        let t = build_checked(src);
        assert!(t.groups.as_slice().iter().any(|g| g.filters[1] > 0), "{src}");
        assert!(!t.filters.as_slice().is_empty());
    }
}

/// M4 の単位 C の 2 回目のレビュー：CSS の関数の長さが f64 であふれたら符号の側の ±2²⁵ px（0 にしない）。中身の空の図形・画像
/// （大きさ 0 以下・パスのデータや点のない・href のない）の filter の群は残さず、入れ物・line・移動だけのパス・点 1 つの
/// polyline・`#` の href の画像の群は中身がなくても残す（Chrome の照らし）。
#[test]
fn filter_round2_fixes() {
    let edge = 33_554_432.0;
    for (css, want) in [
        ("blur(1e308in)", vec![edge, edge]),
        ("drop-shadow(1e308in 10px 0 lime)", vec![edge, 10.0, 0.0, 0.0]),
        ("drop-shadow(-1e308in 0)", vec![-edge, 0.0, 0.0, 0.0]),
    ] {
        let t = build_checked(&svg(&format!("<rect width=\"5\" height=\"5\" style=\"filter: {css}\"/>")));
        let p = t.prims.as_slice()[0];
        let nums = &t.prim_nums.as_slice()[p.nums[0] as usize..(p.nums[0] + p.nums[1]) as usize];
        assert_eq!(nums, want.as_slice(), "{css}");
    }
    let f = "<filter id=\"fl\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"100\" height=\"20\"><feFlood flood-color=\"lime\"/></filter>";
    // filter の群の数（群を残さないなら、開くときに積んだ効果も残さない。3 回目のレビュー）
    let groups = |el: &str| {
        let t = build_checked(&svg(&format!("{f}{el}")));
        let n = t.groups.as_slice().iter().filter(|g| g.filters[1] > 0).count();
        let fx = t.effects.as_slice().iter().filter(|e| e.kind == crate::tree::TEMPLATE_FILTER).count();
        assert_eq!(fx, n, "{el}");
        n
    };
    for el in [
        "<rect width=\"0\" height=\"10\" filter=\"url(#fl)\"/>",
        "<rect width=\"-10\" height=\"10\" filter=\"url(#fl)\"/>",
        "<rect style=\"width:auto\" height=\"10\" filter=\"url(#fl)\"/>",
        "<rect width=\"0\" height=\"10\" visibility=\"hidden\" filter=\"url(#fl)\"/>",
        "<rect width=\"0\" height=\"10\" style=\"filter: drop-shadow(0 0 0 red) url(#fl)\"/>",
        "<circle r=\"0\" filter=\"url(#fl)\"/>",
        "<ellipse rx=\"0\" ry=\"5\" filter=\"url(#fl)\"/>",
        "<path filter=\"url(#fl)\"/>",
        "<path d=\"\" filter=\"url(#fl)\"/>",
        "<path d=\"X\" filter=\"url(#fl)\"/>",
        "<path d=\"L1 1\" filter=\"url(#fl)\"/>",
        "<polyline filter=\"url(#fl)\"/>",
        "<polyline points=\"1\" filter=\"url(#fl)\"/>",
        "<polygon points=\"1 1 x\" filter=\"url(#fl)\"/>",
        "<image width=\"10\" height=\"10\" filter=\"url(#fl)\"/>",
        "<image href=\"\" width=\"10\" height=\"10\" filter=\"url(#fl)\"/>",
    ] {
        assert_eq!(groups(el), 0, "{el}");
    }
    for el in [
        "<g filter=\"url(#fl)\"/>",
        "<rect width=\"5\" height=\"5\" visibility=\"hidden\" filter=\"url(#fl)\"/>",
        "<rect width=\"5\" height=\"5\" fill=\"none\" filter=\"url(#fl)\"/>",
        "<line filter=\"url(#fl)\"/>",
        "<ellipse ry=\"5\" filter=\"url(#fl)\"/>",
        "<path d=\"M1 1\" filter=\"url(#fl)\"/>",
        "<path d=\"M1 1 X\" filter=\"url(#fl)\"/>",
        "<polyline points=\"1 1\" filter=\"url(#fl)\"/>",
        "<image href=\"#fl\" width=\"10\" height=\"10\" filter=\"url(#fl)\"/>",
        "<use href=\"#none\" filter=\"url(#fl)\"/>",
        "<g filter=\"url(#fl)\"><rect width=\"0\" height=\"5\"/></g>",
        "<svg width=\"0\" filter=\"url(#fl)\"/>",
    ] {
        assert_eq!(groups(el), 1, "{el}");
    }
    // 大きさ 0 の入れ子の svg・symbol：none でない filter があれば描く。引けた url か blur()・drop-shadow() なら子を切らない。
    // 色だけの関数・引けない url なら全部を切る。filter のない形と、use の側の filter は描かない（Chrome と同じ）
    let o = "<filter id=\"o\"><feOffset dx=\"20\"/></filter>";
    // （子の形の数、表示の領域の切り取りの効果があるか）
    let kept = |body: &str| {
        let t = build_checked(&svg(&format!("{o}{body}")));
        // 中身のない filter の群に置く描かない節は数えない（M4 の単位 D2）
        let shapes = t
            .nodes
            .as_slice()
            .iter()
            .filter(|n| n.owner != crate::tree::OWNER_SHAPE && !(n.flags == 0 && n.bounds.is_empty()))
            .count();
        (shapes, t.effects.as_slice().iter().any(|e| e.kind == crate::tree::TEMPLATE_SHAPE))
    };
    let child = "<rect width=\"10\" height=\"10\"/>";
    for (el, want) in [
        (format!("<svg width=\"0\" height=\"10\" filter=\"url(#o)\">{child}</svg>"), (1, false)),
        (format!("<svg width=\"0\" height=\"10\" viewBox=\"0 0 10 10\" filter=\"url(#o)\">{child}</svg>"), (1, false)),
        (format!("<svg width=\"0\" height=\"10\" style=\"filter: blur(0)\">{child}</svg>"), (1, false)),
        (format!("<svg width=\"0\" height=\"10\" style=\"filter: opacity(1)\">{child}</svg>"), (1, true)),
        (format!("<svg width=\"0\" height=\"10\" filter=\"url(#none)\">{child}</svg>"), (1, true)),
        (format!("<svg width=\"0\" height=\"10\">{child}</svg>"), (0, false)),
        (format!("<svg width=\"0\" height=\"10\" overflow=\"visible\">{child}</svg>"), (1, false)),
        (
            format!("<symbol id=\"s\" width=\"0\" height=\"10\" filter=\"url(#o)\">{child}</symbol><use href=\"#s\"/>"),
            (1, false),
        ),
        (format!("<symbol id=\"s\">{child}</symbol><use href=\"#s\" width=\"0\" filter=\"url(#o)\"/>"), (0, false)),
    ] {
        assert_eq!(kept(&el), want, "{el}");
    }
    // 根の svg の filter の効果：大きさの決まる文書は根の CSS の箱の座標系（viewBox の前）と箱、大きさを中身で決める文書は中身の
    // 座標系と外接矩形（clip-path・mask と同じ。仮で、D2 で照らす）
    let root_fx = |attrs: &str| {
        let t = build_checked(&format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" {attrs} filter=\"url(#o)\">{o}<rect x=\"20\" y=\"20\" width=\"5\" height=\"5\"/></svg>"
        ));
        let fx: Vec<_> = t
            .effects
            .as_slice()
            .iter()
            .filter(|e| e.kind == crate::tree::TEMPLATE_FILTER)
            .map(|e| (e.bbox, e.transform))
            .collect();
        assert_eq!(fx.len(), 1, "{attrs}");
        fx[0]
    };
    let r = |x0, y0, x1, y1| crate::geom::Rect { x0, y0, x1, y1 };
    let id = crate::geom::Transform::IDENTITY;
    let moved = crate::geom::Transform { e: 3.0, f: 4.0, ..id };
    assert_eq!(root_fx("width=\"100\" height=\"80\" viewBox=\"10 10 50 40\""), (r(0.0, 0.0, 100.0, 80.0), id));
    assert_eq!(root_fx("width=\"100\" height=\"80\" transform=\"translate(3 4)\""), (r(0.0, 0.0, 100.0, 80.0), moved));
    assert_eq!(root_fx(""), (r(20.0, 20.0, 25.0, 25.0), id));
}

/// filter の道（集めるたどり・`open_filters`・群の閉じ・大きさ 0 の入れ子の svg）は、深い入れ子でも 128 KiB のスタックで回る
/// （再帰しない。debug と release の両方。3 回目のレビュー）。
#[test]
fn filter_paths_on_a_small_stack() {
    use sumie_testkit::stack::on_small_stack;
    let f = "<filter id=\"f\"><feOffset dx=\"1\"/><feMerge><feMergeNode/><feMergeNode in=\"SourceGraphic\"/></feMerge></filter>";
    let cases = [
        // url の filter の入れ子
        (
            format!(
                "{f}{}<rect width=\"5\" height=\"5\"/>{}",
                "<g filter=\"url(#f)\">".repeat(3000),
                "</g>".repeat(3000)
            ),
            3000,
        ),
        // 規則で当たる CSS の関数と url の入れ子
        (
            format!(
                "<style>g {{ filter: blur(1px) url(#f) invert(1) }}</style>{f}{}<rect width=\"5\" height=\"5\"/>{}",
                "<g>".repeat(20_000),
                "</g>".repeat(20_000)
            ),
            20_000,
        ),
        // 大きさ 0 の入れ子の svg の filter（色だけの関数：表示の領域で切るので、中の svg の filter を断らない）
        (
            format!(
                "{f}{}<rect width=\"5\" height=\"5\"/>{}",
                "<svg width=\"0\" height=\"10\" style=\"filter: opacity(1)\">".repeat(2000),
                "</svg>".repeat(2000)
            ),
            2000,
        ),
    ];
    for (body, groups) in cases {
        let src = svg(&body);
        let n = on_small_stack(move || {
            let limits = crate::limits::Limits { depth: 200_000, nodes: 400_000, ..crate::limits::Limits::DEFAULT };
            let opts = ParseOptions { limits, ..ParseOptions::DEFAULT };
            let d = crate::doc::parse(src.as_bytes(), &opts, &Never).unwrap();
            let b = crate::budget::Budget::new(crate::error::Stage::Build, u64::MAX, u64::MAX, &Never);
            let t = super::build_tree(&d, &crate::Resources::NONE, &b).unwrap();
            t.groups.as_slice().iter().filter(|g| g.filters[1] > 0).count()
        });
        assert_eq!(n, groups);
    }
}

/// filter の宣言のある要素の多い文書の見積もりは、opacity の文書と同じ程度の比に収まる（filter の並びの手間を型紙への道の
/// 上限に入れない・宣言の値から項と数の欄を数える。3 回目のレビュー：5 万の drop-shadow で手間 21 倍・山 20 倍だった）。
#[test]
fn many_filtered_elements_estimate_tightly() {
    let ratio = |style: &str| {
        let src = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"100\" height=\"100\"><style>{style}</style>{}</svg>",
            "<path class=\"s\" d=\"M0 0L10 10\"/>".repeat(5000)
        );
        let mut pw = Watch::default();
        let d = crate::doc::parse_watch(src.as_bytes(), &ParseOptions::DEFAULT, &Never, &mut pw).unwrap();
        let e = d.estimate_build_watch(&crate::Resources::NONE, &Never, &mut Watch::default()).unwrap();
        let b = crate::budget::Budget::new(crate::error::Stage::Build, u64::MAX, u64::MAX, &Never);
        super::build_tree(&d, &crate::Resources::NONE, &b).unwrap();
        let w = Watch::of(&b);
        assert!(w.work <= e.work && w.peak <= e.peak_bytes, "{style}");
        (e.work as f64 / w.work as f64, e.peak_bytes as f64 / w.peak as f64, pw.work as f64)
    };
    let base = ratio(".s{opacity: .5}");
    // 読む段の手間も opacity の文書と同じ程度（規則の宣言を要素ごとになめ直さない。4 回目のレビュー）
    let long = format!(".s{{filter: {}}}", "invert() ".repeat(25));
    let r = ratio(&long);
    assert!(r.2 < base.2 * 1.2, "{r:?} / {base:?}");
    for style in [
        ".s{filter: drop-shadow(0 1px 2px rgba(0,0,0,.3))}",
        ".s{filter: url(#none)}",
        ".s{filter: invert(1) blur(2px)}",
    ] {
        let r = ratio(style);
        assert!(r.0 < base.0 * 1.5 && r.1 < base.1 * 2.5 && r.2 < base.2 * 1.2, "{style}: {r:?} / {base:?}");
    }
}

/// feImage のプリミティブ（置き場の順）の型紙の中身の描く節（切り取りの形の節を除く。型紙がなければ None）。M4 の単位 C2。
fn image_nodes(t: &Tree) -> Vec<Option<Vec<crate::tree::PathNode>>> {
    t.prims
        .as_slice()
        .iter()
        .filter(|p| p.kind == crate::tree::filter::P_IMAGE)
        .map(|p| {
            if p.image == crate::xml::NONE {
                return None;
            }
            let tm = t.templates.as_slice()[p.image as usize];
            assert_eq!(tm.kind, crate::tree::TEMPLATE_IMAGE);
            assert_eq!(tm.node, p.href);
            let nodes: Vec<_> = t.nodes.as_slice()[tm.first as usize..tm.end as usize]
                .iter()
                .filter(|n| n.owner != crate::tree::OWNER_SHAPE)
                .copied()
                .collect();
            assert!(nodes.iter().all(|n| n.owner == p.image + 1));
            Some(nodes)
        })
        .collect()
}

/// 1 つの feImage（`#t` を指す）を持つ filter を使う rect と、`body` の文書を断らずに作り、型紙の中身の節を返す。
fn one_image(body: &str) -> Option<Vec<crate::tree::PathNode>> {
    let src = svg(&format!(
        "<filter id=\"g\"><feImage href=\"#t\"/></filter>{body}<rect width=\"5\" height=\"5\" filter=\"url(#g)\"/>"
    ));
    let t = build_checked(&src);
    assert!(t.templates.as_slice().windows(2).all(|w| w[0].node <= w[1].node), "{body}");
    let mut v = image_nodes(&t);
    assert_eq!(v.len(), 1, "{body}");
    v.pop().unwrap()
}

/// M4 の単位 C2：feImage の参照先を描くか（Chrome の照らし）。defs・display: none の g の中・clipPath・pattern・mask・
/// marker の中、入れ子の svg・use・a・image・選ばれた switch の子は描き、自分の display が none・contents、symbol、選ばれない
/// switch の子、content-visibility: hidden・条件が偽の祖先の中、グラデーション、根は描かない。
#[test]
fn feimage_targets() {
    let r = "<rect id=\"t\" width=\"3\" height=\"3\"/>";
    for body in [
        format!("<defs>{r}</defs>"),
        r.to_string(),
        format!("<g display=\"none\">{r}</g>"),
        format!("<g style=\"display:none\"><g>{r}</g></g>"),
        format!("<clipPath id=\"c\">{r}</clipPath>"),
        format!("<pattern id=\"p\" width=\"5\" height=\"5\">{r}</pattern>"),
        format!("<mask id=\"m\">{r}</mask>"),
        format!("<marker id=\"k\">{r}</marker>"),
        format!("<switch>{r}<rect width=\"1\" height=\"1\"/></switch>"),
        "<svg id=\"t\" width=\"9\" height=\"9\"><rect width=\"3\" height=\"3\"/></svg>".to_string(),
        "<defs><rect id=\"r\" width=\"3\" height=\"3\"/></defs><use id=\"t\" href=\"#r\"/>".to_string(),
        "<a id=\"t\"><rect width=\"3\" height=\"3\"/></a>".to_string(),
        "<g id=\"t\" visibility=\"hidden\"><rect width=\"3\" height=\"3\"/><rect width=\"3\" height=\"3\" visibility=\"visible\"/></g>"
            .to_string(),
        "<g id=\"t\" opacity=\"0.5\"><rect width=\"3\" height=\"3\"/></g>".to_string(),
    ] {
        let n = one_image(&body).unwrap_or_else(|| panic!("描く：{body}"));
        assert_eq!(n.len(), 1, "{body}");
    }
    for body in [
        "<rect id=\"t\" width=\"3\" height=\"3\" display=\"none\"/>",
        "<defs><g id=\"t\" style=\"display:contents\"><rect width=\"3\" height=\"3\"/></g></defs>",
        "<symbol id=\"t\"><rect width=\"3\" height=\"3\"/></symbol>",
        "<switch><rect width=\"1\" height=\"1\"/><rect id=\"t\" width=\"3\" height=\"3\"/></switch>",
        "<g style=\"content-visibility:hidden\"><rect id=\"t\" width=\"3\" height=\"3\"/></g>",
        "<g requiredExtensions=\"x\"><rect id=\"t\" width=\"3\" height=\"3\"/></g>",
        "<rect id=\"t\" width=\"3\" height=\"3\" requiredExtensions=\"x\"/>",
        "<linearGradient id=\"t\"><stop offset=\"0\"/></linearGradient>",
        "<filter id=\"t\"/>",
    ] {
        assert!(one_image(body).is_none(), "描かない：{body}");
    }
    // 根は描かない（filter を使う要素はどれも根の子孫で、輪になる）
    let t = build_checked(
        "<svg id=\"t\" xmlns=\"http://www.w3.org/2000/svg\" width=\"9\" height=\"9\"><filter id=\"g\"><feImage href=\"#t\"/></filter>\
         <rect width=\"5\" height=\"5\" filter=\"url(#g)\"/></svg>",
    );
    assert_eq!(image_nodes(&t), [None]);
    // 引けない参照も参照先なし（外の参照・data: の画像は単位 C3）
    for h in ["#none", "#"] {
        let t = build_checked(&svg(&format!(
            "<rect id=\"t\" width=\"3\" height=\"3\"/><filter id=\"g\"><feImage href=\"{h}\"/></filter>\
             <rect width=\"5\" height=\"5\" filter=\"url(#g)\"/>"
        )));
        assert_eq!(image_nodes(&t), [None], "{h}");
    }
}

/// M4 の単位 C2：型紙の中身は参照先の文書の親のユーザー座標系（祖先の変形は掛けず、自分の変形・x・y・viewBox は掛ける）で、
/// 様式は文書の位置のもの（祖先から受け継ぐ）。
#[test]
fn feimage_template_space() {
    let n = one_image(
        "<g transform=\"translate(10 0)\" fill=\"#00ff00\"><rect id=\"t\" transform=\"translate(1 2)\" width=\"3\" height=\"3\"/></g>",
    )
    .unwrap();
    assert_eq!(n[0].transform, crate::geom::Transform { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: 1.0, f: 2.0 });
    assert_eq!(n[0].fill, [0.0, 255.0, 0.0, 1.0]);
    let n = one_image(
        "<g transform=\"scale(3)\"><svg id=\"t\" x=\"1\" y=\"2\" width=\"10\" height=\"10\" viewBox=\"0 0 5 5\"><rect width=\"3\" height=\"3\"/></svg></g>",
    )
    .unwrap();
    assert_eq!(n[0].transform, crate::geom::Transform { a: 2.0, b: 0.0, c: 0.0, d: 2.0, e: 1.0, f: 2.0 });
    let n = one_image(
        "<defs><rect id=\"r\" width=\"3\" height=\"3\"/></defs><g transform=\"scale(3)\"><use id=\"t\" href=\"#r\" x=\"4\"/></g>",
    )
    .unwrap();
    assert_eq!(n[0].transform, crate::geom::Transform { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: 4.0, f: 0.0 });
    // 描く木の中の参照先は、描く木にも型紙にも節を作る
    let t = build_checked(&svg(
        "<filter id=\"g\"><feImage href=\"#t\"/></filter><g transform=\"translate(10 0)\"><rect id=\"t\" width=\"3\" height=\"3\"/></g>\
         <rect width=\"5\" height=\"5\" filter=\"url(#g)\"/>",
    ));
    let main: Vec<_> = t.nodes.as_slice().iter().filter(|n| n.owner == 0).collect();
    assert_eq!(main.len(), 2);
    assert_eq!(main[0].transform, crate::geom::Transform { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: 10.0, f: 0.0 });
    assert_eq!(image_nodes(&t)[0].as_ref().unwrap()[0].transform, crate::geom::Transform::IDENTITY);
}

/// M4 の単位 C2：入れ子の参照先・同じ参照先を指す feImage・参照先の中のまだ描かない要素・型紙の並び。
#[test]
fn feimage_nested_targets() {
    // a の中に b：a の型紙は 2 つ、b の型紙は 1 つの節。同じ参照先は同じ型紙
    let t = build_checked(&svg(
        "<filter id=\"g\"><feImage href=\"#b\"/><feImage href=\"#a\"/><feImage href=\"#b\"/></filter>\
         <defs><g id=\"a\"><rect id=\"b\" width=\"3\" height=\"3\"/><rect width=\"1\" height=\"1\"/></g></defs>\
         <rect width=\"5\" height=\"5\" filter=\"url(#g)\"/>",
    ));
    let v = image_nodes(&t);
    let lens: Vec<_> = v.iter().map(|n| n.as_ref().map(Vec::len)).collect();
    assert_eq!(lens, [Some(1), Some(2), Some(1)]);
    let p: Vec<_> = t.prims.as_slice().iter().filter(|p| p.kind == crate::tree::filter::P_IMAGE).collect();
    assert_eq!(p[0].image, p[2].image);
    assert!(t.templates.as_slice().windows(2).all(|w| w[0].node <= w[1].node));
    // pattern の中の参照先：pattern の型紙と feImage の型紙の両方に節を作る（並びは節の順）
    let t = build_checked(&svg("<filter id=\"g\"><feImage href=\"#t\"/></filter>\
         <pattern id=\"p\" width=\"5\" height=\"5\"><rect id=\"t\" width=\"3\" height=\"3\"/></pattern>\
         <rect width=\"5\" height=\"5\" fill=\"url(#p)\" filter=\"url(#g)\"/>"));
    let kinds: Vec<_> = t.templates.as_slice().iter().map(|m| m.kind).collect();
    assert_eq!(kinds, [crate::tree::TEMPLATE_PATTERN, crate::tree::TEMPLATE_IMAGE]);
    assert_eq!(image_nodes(&t)[0].as_ref().map(Vec::len), Some(1));
    // 参照先の中のまだ描かない要素は型紙に印を付け、その feImage の filter を使う要素で断る（M4 の単位 E1c）。使われない filter の
    // feImage は断らない
    let later = "<filter id=\"g\"><feImage href=\"#t\"/></filter>\
         <defs><g id=\"t\"><rect width=\"9\" height=\"9\" style=\"offset-path:path('M0 0 L12 12')\"/></g></defs>";
    assert_eq!(
        nyet_of(&svg(&format!("{later}<rect width=\"5\" height=\"5\" filter=\"url(#g)\"/>"))),
        Later::CssTransform
    );
    build_checked(&svg(&format!("{later}<rect width=\"5\" height=\"5\"/>")));
    // 祖先を指す feImage：参照の段は包みも輪に数えるので、要素から filter の並びへの辺を取り除く（url だけなら filter なしで
    // 描き、警告）
    let t = build(&svg(
        "<filter id=\"g\"><feImage href=\"#t\"/></filter><g id=\"t\"><rect width=\"5\" height=\"5\" filter=\"url(#g)\"/></g>",
    ))
    .unwrap();
    assert_eq!(t.nodes.len(), 1);
    assert!(t.groups.as_slice().iter().all(|g| g.filters[1] == 0));
    assert!(t.report().warnings().any(|w| w.kind == crate::report::WarningKind::ReferenceCycle));
    // 文書の位置の祖先から `inherit` で受け継ぐ filter が自分を指す：参照の段が輪を切って警告し、型紙は 1 度だけ作る（描く段は
    // 展開の積み上げで型紙の輪も止める：単位 D2）
    let t = build_checked(&svg("<filter id=\"g\"><feImage href=\"#t\"/></filter>\
         <g filter=\"url(#g)\"><rect id=\"t\" width=\"5\" height=\"5\" filter=\"inherit\"/></g>"));
    assert_eq!(image_nodes(&t)[0].as_ref().map(Vec::len), Some(1));
    assert!(t.report().warnings().any(|w| w.kind == crate::report::WarningKind::ReferenceCycle));
    // 参照先の use の輪は今までどおり断る（型紙の中でも参照の段が辺を取り除く）
    let t = build_checked(&svg("<filter id=\"g\"><feImage href=\"#t\"/></filter>\
         <defs><g id=\"t\"><use href=\"#t\"/><rect width=\"3\" height=\"3\"/></g></defs>\
         <rect width=\"5\" height=\"5\" filter=\"url(#g)\"/>"));
    assert_eq!(image_nodes(&t)[0].as_ref().map(Vec::len), Some(1));
}

/// 描く木の表示の並びのうち、filter と feImage の層の印（種類と `a`）と、塗る節の持ち主（OP_PAINT は 0 と持ち主）。
fn layer_marks(t: &Tree) -> Vec<(u8, u32)> {
    use crate::tree::{OP_FILTER_BEGIN, OP_FILTER_END, OP_IMAGE_BEGIN, OP_IMAGE_END, OP_PAINT};
    t.ops.as_slice()[..t.main_ops as usize]
        .iter()
        .filter_map(|op| match op.kind {
            OP_FILTER_BEGIN | OP_IMAGE_END => Some((op.kind, 0)),
            OP_FILTER_END | OP_IMAGE_BEGIN => Some((op.kind, op.a)),
            OP_PAINT => Some((OP_PAINT, t.nodes.as_slice()[op.a as usize].owner)),
            _ => None,
        })
        .collect()
}

/// 要素を指す feImage の層（M4 の単位 E1c。ADR-209 (1)）：filter の中身のあとに、参照先の型紙の節の写しを OP_IMAGE_BEGIN
/// （木のプリミティブの番号）と OP_IMAGE_END で挟んでプリミティブの順に並べ、OP_FILTER_END が並べた層の数を持つ。参照先の
/// ない feImage・data: の画像・領域の解けない使いは層を並べない。同じ filter を使う要素ごとに並べる。
#[test]
fn feimage_layers_follow_the_filter_content() {
    use crate::tree::{OP_FILTER_BEGIN as FB, OP_FILTER_END as FE, OP_IMAGE_BEGIN as IB, OP_IMAGE_END as IE, OP_PAINT};
    let defs = "<defs><rect id=\"a\" width=\"3\" height=\"3\"/><g id=\"b\"><rect width=\"1\" height=\"1\"/><rect width=\"2\" height=\"2\"/></g></defs>";
    let f =
        "<filter id=\"f\"><feOffset/><feImage href=\"#b\"/><feImage href=\"#none\"/><feImage href=\"#a\"/></filter>";
    let t = build_checked(&svg(&format!("{defs}{f}<rect width=\"5\" height=\"5\" filter=\"url(#f)\"/>")));
    let prim = |k: usize| {
        let at: Vec<u32> = (0..t.prims.len() as u32)
            .filter(|&i| t.prims.as_slice()[i as usize].kind == crate::tree::filter::P_IMAGE)
            .collect();
        at[k]
    };
    let tm = |k: usize| t.prims.as_slice()[prim(k) as usize].image + 1;
    assert_eq!(t.prims.as_slice()[prim(1) as usize].image, crate::xml::NONE);
    assert_eq!(
        layer_marks(&t),
        [
            (FB, 0),
            (OP_PAINT, 0),
            (IB, prim(0)),
            (OP_PAINT, tm(0)),
            (OP_PAINT, tm(0)),
            (IE, 0),
            (IB, prim(2)),
            (OP_PAINT, tm(2)),
            (IE, 0),
            (FE, 2)
        ]
    );
    // 型紙の鎖：filter の頭の feImage から、参照先を持つものだけを順につなぐ
    let d = t.filters.as_slice()[0];
    assert_eq!(d.first_image, prim(0));
    assert_eq!(t.prims.as_slice()[prim(0) as usize].next_image, prim(2));
    assert_eq!(t.prims.as_slice()[prim(2) as usize].next_image, crate::xml::NONE);
    // 2 つの要素が使う：使いごとに並べる。群の filter の並び（url を 2 つ）は 1 つの層の 2 つの区間で、feImage の層は区間の順・
    // プリミティブの順に並び、終わりが層の数（4）を持つ（M4 の単位 E1d。ADR-210 (2)）
    let t = build_checked(&svg(&format!(
        "{defs}{f}<rect width=\"5\" height=\"5\" filter=\"url(#f)\"/><rect width=\"4\" height=\"4\" filter=\"url(#f) url(#f)\"/>"
    )));
    let m = layer_marks(&t);
    assert_eq!(m.iter().filter(|x| x.0 == IB).count(), 6);
    assert_eq!(m.iter().filter(|x| *x == &(FE, 2)).count(), 1);
    assert_eq!(m.iter().filter(|x| *x == &(FE, 4)).count(), 1);
    let tail: Vec<u8> = m.iter().skip(10).map(|x| x.0).collect();
    assert_eq!(
        tail,
        [FB, OP_PAINT, IB, OP_PAINT, OP_PAINT, IE, IB, OP_PAINT, IE, IB, OP_PAINT, OP_PAINT, IE, IB, OP_PAINT, IE, FE]
    );
    // 領域の解けない使い（objectBoundingBox の単位で外接矩形が空）は層を並べない。data: の画像も並べない
    let t = build_checked(&svg(&format!("{defs}{f}<g filter=\"url(#f)\"/>")));
    let m: Vec<_> = layer_marks(&t).into_iter().filter(|x| x.0 != OP_PAINT).collect();
    assert_eq!(m, [(FB, 0), (FE, 0)]);
    let src = svg(
        "<filter id=\"f\"><feImage href=\"data:image/x-sumie-fuzz;base64,BQQAyCge/w==\"/></filter><rect width=\"5\" height=\"5\" filter=\"url(#f)\"/>",
    );
    let d = crate::doc::parse(src.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
    let t = d.build(&crate::fuzzing::fuzz_resources(), &Never).unwrap();
    assert_eq!(layer_marks(&t), [(FB, 0), (OP_PAINT, 0), (FE, 0)]);
    // 中身の変形：使いの変形 · 部分領域の原点へのずらし（書かなければ filter の領域の原点。拡大しない）
    let t = build_checked(&svg(&format!(
        "{defs}<filter id=\"u\" filterUnits=\"userSpaceOnUse\" x=\"7\" y=\"9\" width=\"50\" height=\"50\"><feImage href=\"#a\"/><feImage href=\"#a\" x=\"20\"/><feImage href=\"#a\" x=\"-3\" y=\"4.5\" width=\"2\"/></filter>\
         <g transform=\"translate(100 0) scale(2)\"><rect width=\"5\" height=\"5\" filter=\"url(#u)\"/></g>"
    )));
    let shifts: Vec<(f64, f64)> = {
        let ops = &t.ops.as_slice()[..t.main_ops as usize];
        ops.iter()
            .zip(ops.iter().skip(1))
            .filter(|(a, b)| a.kind == IB && b.kind == OP_PAINT)
            .map(|(_, b)| {
                let n = t.nodes.as_slice()[b.a as usize];
                (n.transform.e, n.transform.f)
            })
            .collect()
    };
    assert_eq!(shifts, [(114.0, 18.0), (140.0, 18.0), (94.0, 9.0)]);
}

/// feImage の層の重み（M4 の単位 E1c）：同じ filter を使う要素の数 × feImage の数だけ層を並べても、木を作る段の見積もりの内
/// （url を並べた filter・inherit で受け継ぐ群・入れ子の use・pattern と marker の中身の filter・参照先の中の filter）。
#[test]
fn feimage_layers_fit_the_estimate() {
    use crate::tree::OP_IMAGE_BEGIN as IB;
    let layers = |t: &Tree| t.ops.as_slice().iter().filter(|op| op.kind == IB).count();
    let defs = "<defs><g id=\"t\"><rect width=\"3\" height=\"3\"/><rect width=\"2\" height=\"2\"/></g></defs>";
    let fe = "<feImage href=\"#t\"/>".repeat(30);
    let f = format!("<filter id=\"f\">{fe}</filter>");
    // 200 の要素が 30 の feImage の filter を使う
    let uses = "<rect width=\"5\" height=\"5\" filter=\"url(#f)\"/>".repeat(200);
    assert_eq!(layers(&build_checked(&svg(&format!("{defs}{f}{uses}")))), 6000);
    // url を 4 つ並べた filter の並び × 50
    let lists = "<rect width=\"5\" height=\"5\" filter=\"url(#f) url(#f) blur(1px) url(#f) url(#f)\"/>".repeat(50);
    assert_eq!(layers(&build_checked(&svg(&format!("{defs}{f}{lists}")))), 6000);
    // inherit で受け継ぐ入れ子の群（どの段も自分の層を持つ）
    let n = 40;
    let nest = format!(
        "<g filter=\"url(#f)\">{}<rect width=\"5\" height=\"5\" filter=\"inherit\"/>{}</g>",
        "<g filter=\"inherit\">".repeat(n),
        "</g>".repeat(n)
    );
    assert_eq!(layers(&build_checked(&svg(&format!("{defs}{f}{nest}")))), 30 * (n + 2));
    // use で写す filter つきの要素（入れ子の use：写しごとに層）
    let used = format!(
        "{defs}{f}<defs><rect id=\"u\" width=\"5\" height=\"5\" filter=\"url(#f)\"/><g id=\"v\">{}</g><g id=\"w\">{}</g></defs>{}",
        "<use href=\"#u\"/>".repeat(5),
        "<use href=\"#v\"/>".repeat(5),
        "<use href=\"#w\"/>".repeat(4)
    );
    assert_eq!(layers(&build_checked(&svg(&used))), 30 * 100);
    // pattern と marker の中身の filter（型紙の並びにも層を並べる）
    let tmpl = format!(
        "{defs}{f}<pattern id=\"p\" width=\"8\" height=\"8\" patternUnits=\"userSpaceOnUse\"><rect width=\"4\" height=\"4\" filter=\"url(#f)\"/></pattern>\
         <marker id=\"m\" markerWidth=\"4\" markerHeight=\"4\"><rect width=\"2\" height=\"2\" filter=\"url(#f)\"/></marker>\
         <rect width=\"50\" height=\"50\" fill=\"url(#p)\"/><path d=\"M0 0 L10 0 L20 5\" stroke=\"#000\" marker-mid=\"url(#m)\"/>"
    );
    assert_eq!(layers(&build_checked(&svg(&tmpl))), 60);
    // 参照先の中の要素が別の feImage の filter を使う（参照先の型紙の写しの中にも層）
    let chain = format!(
        "{defs}<filter id=\"g\"><feImage href=\"#t\"/></filter><defs><rect id=\"k\" width=\"4\" height=\"4\" filter=\"url(#g)\"/></defs>\
         <filter id=\"h\">{}</filter>{}",
        "<feImage href=\"#k\"/>".repeat(20),
        "<rect width=\"5\" height=\"5\" filter=\"url(#h)\"/>".repeat(20)
    );
    assert_eq!(layers(&build_checked(&svg(&chain))), 20 * 20 * 2);
}

/// M4 の単位 C2：feImage の型紙の見積もり ≥ 実際（多くの feImage が大きな参照先を指す・入れ子の参照先の鎖・use で広がる
/// 参照先・pattern の中の参照先）。
#[test]
fn feimage_estimates() {
    let rects = "<rect width=\"3\" height=\"3\"/>".repeat(200);
    // 同じ大きな参照先を 300 の feImage が指す
    let fe = "<feImage href=\"#t\"/>".repeat(300);
    build_checked(&svg(&format!(
        "<filter id=\"g\">{fe}</filter><defs><g id=\"t\">{rects}</g></defs><rect width=\"5\" height=\"5\" filter=\"url(#g)\"/>"
    )));
    // 入れ子の参照先の鎖（どの段も参照先：型紙の節は段の数の 2 乗）
    let n = 60;
    let fe: String = (0..n).map(|i| format!("<feImage href=\"#t{i}\"/>")).collect();
    let open: String = (0..n).map(|i| format!("<g id=\"t{i}\"><rect width=\"3\" height=\"3\"/>")).collect();
    let t = build_checked(&svg(&format!(
        "<filter id=\"g\">{fe}</filter><defs>{open}{}</defs><rect width=\"5\" height=\"5\" filter=\"url(#g)\"/>",
        "</g>".repeat(n)
    )));
    let total: usize = image_nodes(&t).iter().map(|v| v.as_ref().unwrap().len()).sum();
    assert_eq!(total, n * (n + 1) / 2);
    // 深い入れ子の参照先の鎖（見積もりの比が最も小さかった形。2 回目のレビュー）
    let n = 400;
    let fe: String = (0..n).map(|i| format!("<feImage href=\"#t{i}\"/>")).collect();
    let open: String = (0..n).map(|i| format!("<g id=\"t{i}\"><rect width=\"3\" height=\"3\"/>")).collect();
    build_checked(&svg(&format!(
        "<filter id=\"g\">{fe}</filter><defs>{open}{}</defs><rect width=\"5\" height=\"5\" filter=\"url(#g)\"/>",
        "</g>".repeat(n)
    )));
    // use で広がる参照先（use の鎖で 4 倍ずつ）を、多くの filter の feImage が指す
    let mut chain = String::from("<rect id=\"u0\" width=\"1\" height=\"1\"/>");
    for i in 1..5 {
        let p = i - 1;
        chain.push_str(&format!(
            "<g id=\"u{i}\"><use href=\"#u{p}\"/><use href=\"#u{p}\"/><use href=\"#u{p}\"/><use href=\"#u{p}\"/></g>"
        ));
    }
    let filters: String = (0..20)
        .map(|i| format!("<filter id=\"f{i}\"><feImage href=\"#u4\"/><feImage href=\"#u3\"/></filter>"))
        .collect();
    let users: String = (0..20).map(|i| format!("<rect width=\"5\" height=\"5\" filter=\"url(#f{i})\"/>")).collect();
    let t = build_checked(&svg(&format!("{filters}<defs>{chain}</defs>{users}")));
    let lens: Vec<_> = image_nodes(&t).iter().take(2).map(|v| v.as_ref().map(Vec::len)).collect();
    assert_eq!(lens, [Some(256), Some(64)]);
    // pattern・marker・mask の中の参照先と、参照先の中の pattern・marker・clip-path・mask・filter
    build_checked(&svg(&format!(
        "<filter id=\"g\"><feImage href=\"#t\"/><feImage href=\"#q\"/></filter><filter id=\"h\"><feOffset/></filter>\
         <clipPath id=\"c\"><rect width=\"2\" height=\"2\"/></clipPath><mask id=\"m\"><rect width=\"2\" height=\"2\" fill=\"white\"/></mask>\
         <marker id=\"k\"><g id=\"q\">{rects}</g></marker>\
         <pattern id=\"p\" width=\"5\" height=\"5\"><g id=\"t\"><path d=\"M0 0L5 5L0 5\" marker-mid=\"url(#k)\"/>\
         <rect width=\"3\" height=\"3\" clip-path=\"url(#c)\" mask=\"url(#m)\" filter=\"url(#h)\"/>{rects}</g></pattern>\
         <rect width=\"5\" height=\"5\" fill=\"url(#p)\" filter=\"url(#g)\" marker-start=\"url(#k)\"/>"
    )));
}

/// M4 の単位 C2 の 1 回目のレビュー：feImage の参照先を描くかは Chrome の箱の規則だけで決まり、型紙の根（marker・clipPath・
/// mask）が参照されているかに依らない（gen24・gen25 の照らし）。
#[test]
fn feimage_box_rules() {
    let r = "<rect id=\"t\" width=\"3\" height=\"3\"/>";
    let user = "<path d=\"M90 90L91 91\" marker-start=\"url(#m)\" clip-path=\"url(#c)\" mask=\"url(#k)\"/>";
    // 描く：参照のない display: none・contents の marker、条件が偽の clipPath・marker（条件を見ない要素）、symbol の中
    for wrap in [
        "<marker id=\"m\" display=\"none\">{r}</marker>",
        "<marker id=\"m\" style=\"display:contents\">{r}</marker>",
        "<marker id=\"m\" display=\"none\"><g>{r}</g></marker>",
        "<clipPath id=\"c\" systemLanguage=\"xx\">{r}</clipPath>",
        "<clipPath id=\"c\" systemLanguage=\"xx\"><g>{r}</g></clipPath>",
        "<marker id=\"m\" systemLanguage=\"xx\">{r}</marker>",
        "<g display=\"none\"><marker id=\"m\">{r}</marker></g>",
        "<switch><clipPath id=\"c\" systemLanguage=\"xx\">{r}</clipPath></switch>",
        "<symbol id=\"s\">{r}</symbol>",
    ] {
        let body = wrap.replace("{r}", r);
        for extra in ["", user] {
            let doc = format!("{body}{extra}");
            assert_eq!(one_image(&doc).map(|n| n.len()), Some(1), "描く：{doc}");
        }
    }
    // 描かない：条件が偽の mask・pattern・defs・symbol、display: none・contents の clipPath・mask・pattern、contents の
    // defs・symbol・a・switch の中
    for wrap in [
        "<mask id=\"k\" systemLanguage=\"xx\">{r}</mask>",
        "<pattern id=\"p\" systemLanguage=\"xx\">{r}</pattern>",
        "<pattern id=\"p\" requiredExtensions=\"x\">{r}</pattern>",
        "<defs systemLanguage=\"xx\">{r}</defs>",
        "<symbol systemLanguage=\"xx\">{r}</symbol>",
        "<clipPath id=\"c\" display=\"none\">{r}</clipPath>",
        "<mask id=\"k\" display=\"none\">{r}</mask>",
        "<pattern display=\"none\">{r}</pattern>",
        "<clipPath id=\"c\" style=\"display:contents\">{r}</clipPath>",
        "<defs style=\"display:contents\">{r}</defs>",
        "<symbol style=\"display:contents\">{r}</symbol>",
        "<a style=\"display:contents\">{r}</a>",
    ] {
        let body = wrap.replace("{r}", r);
        for extra in ["", "<rect width=\"1\" height=\"1\" clip-path=\"url(#c)\" mask=\"url(#k)\"/>"] {
            let doc = format!("{body}{extra}");
            assert!(one_image(&doc).is_none(), "描かない：{doc}");
        }
    }
    // display: contents の g・svg の中は描く（箱を作らない入れ物の子。自分の条件が偽でも：描く木と同じ。2 回目のレビュー・gen26）
    for wrap in [
        "<g style=\"display:contents\">{r}</g>",
        "<svg style=\"display:contents\">{r}</svg>",
        "<g style=\"display:contents\" systemLanguage=\"zz\">{r}</g>",
        "<defs><svg style=\"display:contents\" systemLanguage=\"zz\">{r}</svg></defs>",
    ] {
        let body = wrap.replace("{r}", r);
        assert_eq!(one_image(&body).map(|n| n.len()), Some(1), "{body}");
    }
}

/// M4 の単位 C2 の 1 回目のレビュー：使わない filter の feImage の型紙の中・参照先への道のまだ描かない要素で、描けていた文書を
/// 断らない（型紙に印を付け、filter を描く単位が使うときに断る）。
#[test]
fn feimage_later_marks() {
    // clipPath の子の filter は使わない：型紙の中の switch の contents の子は型紙に印を付けて作り終える
    let doc = svg("<filter id=\"f\"><feImage href=\"#t\"/></filter>\
         <defs><g id=\"t\"><switch><g style=\"display:contents\"><rect width=\"3\" height=\"3\"/></g></switch></g></defs>\
         <clipPath id=\"c\"><rect width=\"5\" height=\"5\" filter=\"url(#f)\"/></clipPath><rect width=\"5\" height=\"5\" clip-path=\"url(#c)\"/>");
    let t = build(&doc).unwrap();
    assert_eq!(t.nodes.as_slice().iter().filter(|n| n.owner == 0).count(), 1);
    let m = t.templates.as_slice().iter().find(|m| m.kind == crate::tree::TEMPLATE_IMAGE).unwrap();
    assert_eq!(crate::tree::code_later(m.later), Some(Later::DisplayContents));
    // 参照先への道の switch の contents の子：参照先の型紙のどれにも印
    let doc = svg(
        "<filter id=\"f\"><feImage href=\"#t\"/><feImage href=\"#u\"/></filter><rect id=\"u\" width=\"2\" height=\"2\"/>\
         <defs><switch><g style=\"display:contents\"><rect id=\"t\" width=\"3\" height=\"3\"/></g></switch></defs>\
         <clipPath id=\"c\"><rect width=\"5\" height=\"5\" filter=\"url(#f)\"/></clipPath><rect width=\"5\" height=\"5\" clip-path=\"url(#c)\"/>",
    );
    let t = build(&doc).unwrap();
    let marks: Vec<_> = t
        .templates
        .as_slice()
        .iter()
        .filter(|m| m.kind == crate::tree::TEMPLATE_IMAGE)
        .map(|m| crate::tree::code_later(m.later))
        .collect();
    assert!(!marks.is_empty());
    assert!(marks.iter().all(|&l| l == Some(Later::DisplayContents)), "{marks:?}");
    // 使う filter の中なら、断る
    let doc = svg("<filter id=\"f\"><feImage href=\"#t\"/></filter>\
         <defs><g id=\"t\"><switch><g style=\"display:contents\"><rect width=\"3\" height=\"3\"/></g></switch></g></defs>\
         <rect width=\"5\" height=\"5\" filter=\"url(#f)\"/>");
    assert!(matches!(build(&doc), Err(Error::Unsupported(_))));
}

/// M4 の単位 C2 の 1 回目のレビュー：節の filter の辺は文書と use の影の木の文脈の和なので、影の木の文脈だけの輪で文書の位置の
/// filter を落とさない。
#[test]
fn feimage_cut_per_context() {
    // 文書の rect は g から f1 を受け継ぐ。use の影の木の rect は use から f2 を受け継ぎ、f2 の feImage が rect を指す（影の木の
    // 文脈だけの輪）
    let doc = svg("<filter id=\"f1\"><feOffset dx=\"1\"/></filter><filter id=\"f2\"><feImage href=\"#r\"/></filter>\
         <g filter=\"url(#f1)\"><rect id=\"r\" width=\"5\" height=\"5\" filter=\"inherit\"/></g>\
         <use href=\"#r\" filter=\"url(#f2)\"/>");
    let t = build_checked(&doc);
    // 群の filter：g の f1・文書の rect の f1（受け継ぐ）・use の f2・影の木の rect の f2・feImage の型紙の rect の f1（文書の
    // 位置の値）
    let n = t.groups.as_slice().iter().filter(|g| g.filters[1] > 0).count();
    assert_eq!(n, 5);
    assert_eq!(image_nodes(&t)[0].as_ref().map(Vec::len), Some(1));
    // 文書の文脈だけの輪（規則が文書の r にだけ当たる）に、影の木の文脈の生きた並びが並ぶ：断る（今の文脈の並びが分からない。
    // 2 回目のレビュー）。use がなければ切る（filter なしで描き、警告）
    let style = "<style>svg > g > rect { filter: url(#f) }</style>";
    let fs = "<filter id=\"f\"><feImage href=\"#r\"/></filter><filter id=\"h\"><feOffset dx=\"1\"/></filter>";
    let g = "<g id=\"w\"><rect id=\"r\" width=\"5\" height=\"5\" filter=\"url(#h)\"/></g>";
    assert_eq!(not_yet(&format!("{style}{fs}{g}<use href=\"#w\" x=\"10\"/>")), Later::Filter);
    let t = build(&svg(&format!("{style}{fs}{g}"))).unwrap();
    assert!(t.groups.as_slice().iter().all(|g| g.filters[1] == 0));
    assert!(t.report().warnings().any(|w| w.kind == crate::report::WarningKind::ReferenceCycle));
}

/// M4 の単位 C2 の 2 回目のレビュー：pattern・marker の型紙の中の feImage の参照先の型紙は、平らにする段が入れ子の範囲として
/// 飛ばし、画素は参照先がない文書と同じ（filter は clipPath の子にだけ付けて使わない）。
#[test]
fn feimage_templates_do_not_draw() {
    let body = |href: &str| {
        svg(&format!(
            "<filter id=\"f\"><feImage href=\"{href}\"/><feImage href=\"#q\"/></filter>\
             <pattern id=\"p\" width=\"20\" height=\"20\" patternUnits=\"userSpaceOnUse\"><rect id=\"t\" width=\"10\" height=\"10\" fill=\"green\"/></pattern>\
             <marker id=\"m\" markerWidth=\"20\" markerHeight=\"20\"><rect id=\"q\" width=\"6\" height=\"6\"/></marker>\
             <clipPath id=\"c\"><rect width=\"100\" height=\"100\" filter=\"url(#f)\"/></clipPath>\
             <rect width=\"60\" height=\"60\" fill=\"url(#p)\" clip-path=\"url(#c)\"/>\
             <path d=\"M70 70L80 80\" stroke=\"black\" marker-start=\"url(#m)\"/>"
        ))
    };
    let t = build(&body("#t")).unwrap();
    assert_eq!(t.templates.as_slice().iter().filter(|m| m.kind == crate::tree::TEMPLATE_IMAGE).count(), 2);
    let (a, b) = (alpha_at(&body("#t")), alpha_at(&body("#none")));
    for y in 0..100 {
        for x in 0..100 {
            assert_eq!(a(x, y), b(x, y), "({x}, {y})");
        }
    }
}

/// M4 の単位 E1c の 1 回目のレビュー：feImage の参照先の型紙の見える矩形（`Template::region`。Chrome が参照先を描く層を切る箱。
/// ADR-209 (2)(b)）と、切らない印（`vis_all`）。値は Chrome 158 の絵（参照先に大きな feFlood の filter を掛けた層の箱）と同じ。
#[test]
fn feimage_visible_boxes() {
    let vis = |body: &str| {
        let src = svg(&format!(
            "<filter id=\"g\"><feImage href=\"#t\"/></filter><marker id=\"m\" markerWidth=\"4\" markerHeight=\"4\"><rect width=\"4\" height=\"4\"/></marker>\
             {body}<rect width=\"5\" height=\"5\" filter=\"url(#g)\"/>"
        ));
        let t = build_checked(&src);
        let m = t.templates.as_slice().iter().find(|m| m.kind == crate::tree::TEMPLATE_IMAGE).copied().unwrap();
        (m.region, m.vis_all)
    };
    let s2 = core::f64::consts::SQRT_2;
    let tri = "d=\"M20 8 L36 8 L28 20 Z\" stroke=\"#000\" stroke-width=\"2\"";
    let line = "x1=\"20\" y1=\"10\" x2=\"36\" y2=\"14\" stroke=\"#000\" stroke-width=\"4\"";
    let cases: &[(&str, [f64; 4], u8)] = &[
        // 線のない図形は外接矩形。参照先自身の変形は掛かる（型紙の座標系は参照先の親のユーザー座標系）
        ("<rect id=\"t\" x=\"10\" y=\"8\" width=\"20\" height=\"10\"/>", [10.0, 8.0, 30.0, 18.0], 0),
        (
            "<rect id=\"t\" transform=\"translate(5 3)\" x=\"10\" y=\"8\" width=\"20\" height=\"10\"/>",
            [15.0, 11.0, 35.0, 21.0],
            0,
        ),
        // rect・circle・ellipse の線は太さの半分（角の種類・miterlimit を見ない）。太さ 0・種類 none は線がない
        (
            "<rect id=\"t\" x=\"10\" y=\"8\" width=\"20\" height=\"10\" stroke=\"#000\" stroke-width=\"4\" stroke-miterlimit=\"9\"/>",
            [8.0, 6.0, 32.0, 20.0],
            0,
        ),
        (
            "<circle id=\"t\" cx=\"20\" cy=\"14\" r=\"5\" stroke=\"#000\" stroke-width=\"2\" stroke-linecap=\"square\"/>",
            [14.0, 8.0, 26.0, 20.0],
            0,
        ),
        (
            "<rect id=\"t\" x=\"10\" y=\"8\" width=\"20\" height=\"10\" stroke=\"#000\" stroke-width=\"0\"/>",
            [10.0, 8.0, 30.0, 18.0],
            0,
        ),
        ("<rect id=\"t\" x=\"10\" y=\"8\" width=\"20\" height=\"10\" stroke-width=\"4\"/>", [10.0, 8.0, 30.0, 18.0], 0),
        // パス：角が miter なら miterlimit（既定 4）、bevel・round は 1、四角い端は √2
        (&format!("<path id=\"t\" {tri}/>"), [16.0, 4.0, 40.0, 24.0], 0),
        (&format!("<path id=\"t\" {tri} stroke-miterlimit=\"10\"/>"), [10.0, -2.0, 46.0, 30.0], 0),
        (&format!("<path id=\"t\" {tri} stroke-linejoin=\"bevel\"/>"), [19.0, 7.0, 37.0, 21.0], 0),
        (
            &format!("<path id=\"t\" {tri} stroke-linejoin=\"round\" stroke-linecap=\"square\"/>"),
            [20.0 - s2, 8.0 - s2, 36.0 + s2, 20.0 + s2],
            0,
        ),
        (
            "<polygon id=\"t\" points=\"20,8 36,8 28,20\" stroke=\"#000\" stroke-width=\"2\" stroke-miterlimit=\"1.5\" stroke-linecap=\"square\"/>",
            [18.5, 6.5, 37.5, 21.5],
            0,
        ),
        // 移動と直線 1 つだけ（line・2 点の polyline・頭に移動の続く path）：四角い端なら √2、ほかは 1（miterlimit を見ない）
        (&format!("<line id=\"t\" {line}/>"), [18.0, 8.0, 38.0, 16.0], 0),
        (
            &format!("<line id=\"t\" {line} stroke-linecap=\"square\"/>"),
            [20.0 - 2.0 * s2, 10.0 - 2.0 * s2, 36.0 + 2.0 * s2, 14.0 + 2.0 * s2],
            0,
        ),
        ("<polyline id=\"t\" points=\"20,10 36,14\" stroke=\"#000\" stroke-width=\"4\"/>", [18.0, 8.0, 38.0, 16.0], 0),
        (
            "<path id=\"t\" d=\"M46 26 M2 2 M20 10 L36 14\" stroke=\"#000\" stroke-width=\"4\"/>",
            [18.0, 8.0, 38.0, 16.0],
            0,
        ),
        // 直線のあとに移動が続けば、ほかのパスと同じ（miterlimit。末尾の移動の点は箱に入らない）。移動だけのパスは点の箱
        ("<path id=\"t\" d=\"M20 10 L36 14 M46 26\" stroke=\"#000\" stroke-width=\"4\"/>", [12.0, 2.0, 44.0, 22.0], 0),
        ("<path id=\"t\" d=\"M20 16\" stroke=\"#000\" stroke-width=\"2\"/>", [16.0, 12.0, 24.0, 20.0], 0),
        // 塗りも線もない図形・hidden は入り、display: none は入らない
        (
            "<g id=\"t\"><rect x=\"10\" y=\"8\" width=\"4\" height=\"4\" fill=\"none\"/><rect x=\"20\" y=\"12\" width=\"4\" height=\"4\" visibility=\"hidden\"/><rect x=\"40\" y=\"30\" width=\"4\" height=\"4\" display=\"none\"/></g>",
            [10.0, 8.0, 24.0, 16.0],
            0,
        ),
        // 幅か高さが 0 の箱（線のない横線・縦線・点）は、面積のある箱と合わせると消える（順に依らない）
        (
            "<g id=\"t\"><path d=\"M40 2 L40 30\"/><path d=\"M2 30 L50 30\"/><rect x=\"10\" y=\"8\" width=\"20\" height=\"10\"/><path d=\"M44 6\"/><line x1=\"0\" y1=\"1\" x2=\"60\" y2=\"1\"/></g>",
            [10.0, 8.0, 30.0, 18.0],
            0,
        ),
        // それだけなら残り（面積 0 の箱は何も通さない）、斜めに写せば面積が付いて外の和に入る
        ("<g id=\"t\"><path d=\"M10 4 L40 4\"/></g>", [10.0, 4.0, 40.0, 4.0], 0),
        (
            "<g id=\"t\"><g transform=\"matrix(1 1 -1 1 0 0)\"><path d=\"M12 0 L12 9\"/><path d=\"M10 4 L40 4\"/></g><rect x=\"10\" y=\"8\" width=\"20\" height=\"10\"/></g>",
            [6.0, 8.0, 36.0, 44.0],
            0,
        ),
        // 群の変形で写した和。入れ子の svg の表示の領域では切らない
        (
            "<g id=\"t\" transform=\"translate(2 1)\"><g transform=\"scale(2)\"><rect x=\"5\" y=\"4\" width=\"10\" height=\"5\" stroke=\"#000\" stroke-width=\"2\"/></g><rect x=\"0\" y=\"0\" width=\"3\" height=\"3\"/></g>",
            [2.0, 1.0, 34.0, 21.0],
            0,
        ),
        (
            "<svg id=\"t\" x=\"5\" y=\"5\" width=\"10\" height=\"10\"><rect width=\"30\" height=\"30\"/></svg>",
            [5.0, 5.0, 35.0, 35.0],
            0,
        ),
        // marker を付けた図形があれば切らない。箱が有限でないとき（線の太さ × 倍・変形であふれる）も切らない
        (
            "<g id=\"t\"><rect x=\"10\" y=\"8\" width=\"20\" height=\"10\"/><path d=\"M10 10 L20 10\" stroke=\"#000\" marker-end=\"url(#m)\"/></g>",
            [9.5, 8.0, 30.0, 18.0],
            1,
        ),
        (
            "<polygon id=\"t\" points=\"20,8 36,8 28,20\" stroke=\"#000\" stroke-width=\"4\" stroke-miterlimit=\"1e308\"/>",
            [0.0; 4],
            1,
        ),
        (
            "<g id=\"t\"><rect x=\"10\" y=\"8\" width=\"20\" height=\"10\"/><g transform=\"scale(1e10)\"><polygon points=\"20,8 36,8 28,20\" stroke=\"#000\" stroke-width=\"4\" stroke-miterlimit=\"1e300\"/></g></g>",
            [10.0, 8.0, 30.0, 18.0],
            1,
        ),
        (
            "<polygon id=\"t\" transform=\"scale(1e10)\" points=\"20,8 36,8 28,20\" stroke=\"#000\" stroke-width=\"4\" stroke-miterlimit=\"1e300\"/>",
            [0.0; 4],
            1,
        ),
        // 座標や変形そのものがあふれる中身は描かないので、箱も足さない（切る）
        (
            "<g id=\"t\"><rect x=\"10\" y=\"8\" width=\"20\" height=\"10\"/><g transform=\"scale(1e200)\"><rect x=\"1e200\" y=\"1\" width=\"1e200\" height=\"2\"/></g></g>",
            [10.0, 8.0, 30.0, 18.0],
            0,
        ),
        (
            "<g id=\"t\"><rect x=\"10\" y=\"8\" width=\"20\" height=\"10\"/><g transform=\"scale(1e200)\"><g transform=\"scale(1e200)\"><rect x=\"1\" y=\"1\" width=\"2\" height=\"2\"/></g></g></g>",
            [10.0, 8.0, 30.0, 18.0],
            0,
        ),
        // 何もない参照先は 0 の矩形
        ("<g id=\"t\"/>", [0.0; 4], 0),
    ];
    for (body, want, all) in cases {
        let (got, vis_all) = vis(body);
        assert!(got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-9), "{body}: {got:?}");
        assert_eq!(vis_all, *all, "{body}");
    }
}

/// M4 の単位 E1c の 3 回目のレビュー：feImage の参照先の型紙の % の長さの印（`Template::rel`）と、参照先の最も近い表示の領域
/// （`Template::view`。ADR-209 (1)(e)）。印は Chrome 158 が「表示の領域 → 部分領域」の写しで描く形と同じ（箱を作る要素の、その
/// 種類に効く幾何のプロパティと、図形の計算した stroke-width・stroke-dasharray・stroke-dashoffset の %。描かれなくても数える）。
/// 見積もり ≥ 実際（破線の宣言を線のない図形でも読む分）も `build_checked` が確かめる。
#[test]
fn feimage_percent_marks() {
    let mark = |attrs: &str, body: &str| {
        let src = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"64\" height=\"40\" {attrs}><filter id=\"g\"><feImage href=\"#t\"/></filter>\
             <style>.w{{width:50%}}.sw{{stroke-width:5%}}</style>{body}<rect width=\"5\" height=\"5\" filter=\"url(#g)\"/></svg>"
        );
        let t = build_checked(&src);
        let m = t.templates.as_slice().iter().find(|m| m.kind == crate::tree::TEMPLATE_IMAGE).copied().unwrap();
        (m.rel, m.view)
    };
    let q = "x=\"10\" y=\"8\" width=\"30\" height=\"16\"";
    let counted: Vec<String> = [
        // rect・circle・ellipse・line・image の幾何（属性でも CSS でも。片方の軸だけでも）
        "<rect id=\"t\" x=\"10%\" width=\"20\" height=\"10\"/>",
        "<rect id=\"t\" y=\"10%\" width=\"20\" height=\"10\"/>",
        "<rect id=\"t\" width=\"50%\" height=\"10\"/>",
        "<rect id=\"t\" width=\"20\" height=\"50%\"/>",
        "<rect id=\"t\" width=\"20\" height=\"10\" rx=\"10%\"/>",
        "<rect id=\"t\" width=\"20\" height=\"10\" ry=\"10%\"/>",
        "<rect id=\"t\" height=\"10\" style=\"width:50%\"/>",
        "<rect id=\"t\" height=\"10\" class=\"w\"/>",
        "<circle id=\"t\" cx=\"50%\" r=\"4\"/>",
        "<circle id=\"t\" cy=\"50%\" r=\"4\"/>",
        "<circle id=\"t\" r=\"10%\"/>",
        "<ellipse id=\"t\" cx=\"50%\" rx=\"4\" ry=\"3\"/>",
        "<ellipse id=\"t\" cy=\"50%\" rx=\"4\" ry=\"3\"/>",
        "<ellipse id=\"t\" rx=\"10%\" ry=\"3\"/>",
        "<ellipse id=\"t\" rx=\"4\" ry=\"10%\"/>",
        "<line id=\"t\" x1=\"10%\" x2=\"30\" stroke=\"#000\"/>",
        "<line id=\"t\" y1=\"10%\" x2=\"30\" stroke=\"#000\"/>",
        "<line id=\"t\" x2=\"80%\" stroke=\"#000\"/>",
        "<line id=\"t\" x2=\"30\" y2=\"80%\"/>",
        "<image id=\"t\" x=\"10%\" width=\"8\" height=\"8\"/>",
        "<image id=\"t\" y=\"10%\" width=\"8\" height=\"8\"/>",
        "<image id=\"t\" width=\"50%\" height=\"8\"/>",
        "<image id=\"t\" width=\"8\" height=\"50%\"/>",
        // use の x・y、use の先、symbol（use に大きさがなければ 100%）、入れ子の svg（書かない大きさは 100%）
        &format!("<defs><rect id=\"r\" {q}/></defs><use id=\"t\" href=\"#r\" x=\"10%\"/>"),
        &format!("<defs><rect id=\"r\" {q}/></defs><use id=\"t\" href=\"#r\" y=\"10%\"/>"),
        "<use id=\"t\" href=\"#none\" x=\"10%\"/>",
        // use の x・y は属性の単位：CSS の x・y が長さで上書きしても数える。負・0 の % も
        &format!("<defs><rect id=\"r\" {q}/></defs><use id=\"t\" href=\"#r\" x=\"10%\" style=\"x:2px\"/>"),
        &format!("<defs><rect id=\"r\" {q}/></defs><use id=\"t\" href=\"#r\" y=\"10%\" style=\"y:2px\"/>"),
        &format!("<defs><rect id=\"r\" {q}/></defs><use id=\"t\" href=\"#r\" x=\"-5%\"/>"),
        &format!("<defs><rect id=\"r\" {q}/></defs><use id=\"t\" href=\"#r\" x=\"0%\"/>"),
        &format!("<defs><rect id=\"r\" {q}/></defs><g id=\"t\"><use href=\"#r\" x=\" 10% \" style=\"x:2px\"/></g>"),
        "<defs><rect id=\"r\" width=\"50%\" height=\"10\"/></defs><use id=\"t\" href=\"#r\"/>",
        "<defs><rect id=\"r\" width=\"50%\" height=\"10\"/></defs><g id=\"t\"><use href=\"#r\"/></g>",
        &format!("<symbol id=\"s\"><rect {q}/></symbol><use id=\"t\" href=\"#s\"/>"),
        &format!("<symbol id=\"s\"><rect {q}/></symbol><use id=\"t\" href=\"#s\" width=\"64\"/>"),
        &format!("<symbol id=\"s\"><rect {q}/></symbol><use id=\"t\" href=\"#s\" width=\"50%\" height=\"40\"/>"),
        &format!("<svg id=\"t\"><rect {q}/></svg>"),
        &format!("<svg id=\"t\" width=\"64\"><rect {q}/></svg>"),
        &format!("<svg id=\"t\" x=\"0%\" width=\"64\" height=\"40\"><rect {q}/></svg>"),
        &format!("<g id=\"t\"><svg width=\"64\" height=\"50%\"><rect {q}/></svg></g>"),
        // 図形の計算した線の値（受け継いだもの・型紙の外から受け継いだものも。線がなくても。0% も）
        &format!("<rect id=\"t\" {q} stroke=\"#000\" stroke-width=\"5%\"/>"),
        &format!("<rect id=\"t\" {q} stroke-width=\"5%\"/>"),
        &format!("<rect id=\"t\" {q} stroke-width=\"0%\"/>"),
        &format!("<rect id=\"t\" {q} class=\"sw\"/>"),
        &format!("<g id=\"t\" stroke-width=\"5%\"><rect {q}/></g>"),
        &format!("<g stroke-width=\"5%\"><rect id=\"t\" {q}/></g>"),
        &format!("<rect id=\"t\" {q} stroke-dasharray=\"10% 5%\"/>"),
        &format!("<rect id=\"t\" {q} stroke-dasharray=\"4 0%\"/>"),
        &format!("<rect id=\"t\" {q} stroke=\"#000\" stroke-dasharray=\"4 10%\"/>"),
        &format!("<g stroke-dasharray=\"10%\"><rect id=\"t\" {q}/></g>"),
        &format!("<rect id=\"t\" {q} stroke-dashoffset=\"5%\"/>"),
        "<g id=\"t\" stroke-width=\"5%\"><path d=\"M0 0 L8 8\"/></g>",
        "<g id=\"t\" stroke-width=\"5%\"><polyline points=\"0 0 8 8\"/></g>",
        "<g id=\"t\" stroke-width=\"5%\"><polygon points=\"0 0 8 8 0 8\"/></g>",
        "<g id=\"t\" stroke-width=\"5%\"><circle r=\"4\"/><ellipse rx=\"4\" ry=\"2\"/></g>",
        "<g id=\"t\" stroke-width=\"5%\"><line x2=\"8\"/></g>",
        // 箱があれば描かれなくても数える：hidden・不透明度 0・高さ 0・a の中・子孫
        &format!("<g id=\"t\"><rect {q}/><rect width=\"50%\" height=\"10\" visibility=\"hidden\"/></g>"),
        &format!("<g id=\"t\"><rect {q}/><rect width=\"50%\" height=\"10\" opacity=\"0\"/></g>"),
        &format!("<g id=\"t\"><rect {q}/><rect width=\"50%\" height=\"0\"/></g>"),
        &format!("<g id=\"t\"><rect {q}/><a><g><rect width=\"50%\" height=\"10\"/></g></a></g>"),
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    for body in &counted {
        assert_eq!(mark("", body), (1, [64.0, 40.0]), "{body}");
    }
    let plain: Vec<String> = [
        &format!("<rect id=\"t\" {q}/>") as &str,
        // em・グラデーションの %・clipPath・mask・pattern・marker・defs の中身と属性・参照先の filter の %・transform-origin
        "<rect id=\"t\" x=\"1em\" width=\"2em\" height=\"1ex\"/>",
        &format!("<linearGradient id=\"lg\" x2=\"50%\"><stop/></linearGradient><rect id=\"t\" {q} fill=\"url(#lg)\"/>"),
        &format!("<linearGradient id=\"lg\" gradientUnits=\"userSpaceOnUse\" x2=\"50%\"><stop/></linearGradient><rect id=\"t\" {q} stroke=\"url(#lg)\"/>"),
        &format!("<clipPath id=\"c\"><rect width=\"50%\" height=\"50%\"/></clipPath><g id=\"t\" clip-path=\"url(#c)\"><rect {q}/></g>"),
        &format!("<mask id=\"m\" x=\"0%\" width=\"50%\"><rect width=\"50%\" height=\"50%\" fill=\"#fff\"/></mask><g id=\"t\" mask=\"url(#m)\"><rect {q}/></g>"),
        &format!("<pattern id=\"p\" width=\"10%\" height=\"10%\"><rect width=\"50%\" height=\"50%\"/></pattern><rect id=\"t\" {q} fill=\"url(#p)\"/>"),
        "<marker id=\"k\" markerWidth=\"4\" markerHeight=\"4\"><rect width=\"50%\" height=\"50%\"/></marker><path id=\"t\" d=\"M2 2 L20 8\" stroke=\"#000\" marker-end=\"url(#k)\"/>",
        &format!("<g id=\"t\"><defs><rect width=\"50%\" height=\"10\"/></defs><rect {q}/></g>"),
        &format!("<filter id=\"b\" x=\"-10%\" y=\"-10%\" width=\"120%\" height=\"120%\"><feOffset dx=\"1\"/></filter><rect id=\"t\" {q} filter=\"url(#b)\"/>"),
        &format!("<rect id=\"t\" {q} transform=\"rotate(10)\" style=\"transform-origin:50% 50%\"/>"),
        // display: none の要素とその中・use の先が display: none・選ばれない switch の子・systemLanguage が偽・知らない要素の中
        &format!("<g id=\"t\"><rect {q}/><rect width=\"50%\" height=\"10\" display=\"none\"/></g>"),
        &format!("<g id=\"t\"><rect {q}/><g display=\"none\"><rect width=\"50%\" height=\"10\"/></g></g>"),
        &format!("<defs><rect id=\"r\" width=\"50%\" height=\"10\" display=\"none\"/></defs><g id=\"t\"><rect {q}/><use href=\"#r\"/></g>"),
        &format!("<switch id=\"t\"><rect {q}/><rect width=\"50%\" height=\"10\"/></switch>"),
        &format!("<g id=\"t\"><rect {q}/><rect width=\"50%\" height=\"10\" systemLanguage=\"x-none\"/></g>"),
        &format!("<g id=\"t\"><rect {q}/><foo><rect width=\"50%\" height=\"10\"/></foo></g>"),
        // 要素の種類に合わないプロパティ
        &format!("<rect id=\"t\" {q} style=\"cx:50%;cy:50%;r:10%\"/>"),
        "<circle id=\"t\" r=\"4\" style=\"width:50%;x:10%;rx:10%\"/>",
        "<ellipse id=\"t\" rx=\"4\" ry=\"3\" style=\"r:10%;width:50%\"/>",
        "<path id=\"t\" d=\"M0 0 L8 8 L0 8 Z\" style=\"x:10%;width:50%\"/>",
        &format!("<g id=\"t\" x=\"10%\" width=\"50%\" style=\"x:10%;width:50%\"><rect {q}/></g>"),
        "<image id=\"t\" width=\"8\" height=\"8\" style=\"rx:10%;cx:50%\"/>",
        &format!("<defs><rect id=\"r\" {q}/></defs><use id=\"t\" href=\"#r\" style=\"cx:50%;width:50%\"/>"),
        // use の CSS の x・y の %（属性がない・属性が長さ）と、読めない属性
        &format!("<defs><rect id=\"r\" {q}/></defs><use id=\"t\" href=\"#r\" style=\"x:10%\"/>"),
        &format!("<defs><rect id=\"r\" {q}/></defs><use id=\"t\" href=\"#r\" style=\"y:10%\"/>"),
        &format!("<defs><rect id=\"r\" {q}/></defs><use id=\"t\" href=\"#r\" x=\"2\" y=\"3\" style=\"x:10%;y:10%\"/>"),
        &format!("<defs><rect id=\"r\" {q}/></defs><use id=\"t\" href=\"#r\" x=\"abc%\"/>"),
        &format!("<defs><rect id=\"r\" {q}/></defs><use id=\"t\" href=\"#r\" x=\"10% 2\"/>"),
        &format!("<svg id=\"t\" width=\"64\" height=\"40\" style=\"cx:50%;width:50%\"><rect {q}/></svg>"),
        "<line id=\"t\" x2=\"30\" stroke=\"#000\" style=\"cx:50%\"/>",
        "<polygon id=\"t\" points=\"0 0 8 8 0 8\" style=\"x:10%\"/>",
        // 大きさを長さで書いた入れ子の svg と symbol の use
        &format!("<svg id=\"t\" x=\"2\" y=\"3\" width=\"64\" height=\"40\"><rect {q}/></svg>"),
        &format!("<symbol id=\"s\"><rect {q}/></symbol><use id=\"t\" href=\"#s\" width=\"64\" height=\"40\"/>"),
        // 図形でない節が受け継いだ線の値・子が上書きした線の値
        "<g id=\"t\" stroke-width=\"5%\"><image width=\"8\" height=\"8\"/></g>",
        &format!("<defs><rect id=\"r\" {q} stroke-width=\"2\"/></defs><g id=\"t\" stroke-width=\"5%\"><use href=\"#r\"/></g>"),
        &format!("<g id=\"t\" stroke-width=\"5%\" stroke-dasharray=\"10%\" stroke-dashoffset=\"5%\"><rect {q} stroke-width=\"2\" stroke-dasharray=\"4\" stroke-dashoffset=\"1\"/></g>"),
        &format!("<g id=\"t\" stroke-dasharray=\"10%\"><rect {q} stroke-dasharray=\"none\"/></g>"),
        // 不正な値
        &format!("<rect id=\"t\" {q} stroke-width=\"-5%\"/>"),
        &format!("<rect id=\"t\" {q} stroke-dasharray=\"-5%\"/>"),
        &format!("<rect id=\"t\" {q} rx=\"abc%\"/>"),
        // rect の width・height の負の % は Chrome も数えない（不正な値）
        "<rect id=\"t\" x=\"10\" y=\"8\" width=\"-5%\" height=\"16\"/>",
        "<rect id=\"t\" x=\"10\" y=\"8\" width=\"30\" height=\"-5%\"/>",
        // Chrome は数える既知の差（ADR-209 (1)(e)）：属性の負の %（rx・ry、circle の r、ellipse の rx・ry、入れ子の svg の
        // width・height）・symbol と svg を指さない use の width と height・描く木に入らない節（大きさ 0 の入れ子の svg・逆に
        // できない変形の節とその中）の %
        &format!("<rect id=\"t\" {q} rx=\"-5%\"/>"),
        &format!("<rect id=\"t\" {q} ry=\"-5%\"/>"),
        "<circle id=\"t\" cx=\"20\" cy=\"20\" r=\"-5%\"/>",
        "<ellipse id=\"t\" cx=\"20\" cy=\"20\" rx=\"-5%\" ry=\"4\"/>",
        &format!("<svg id=\"t\" width=\"-5%\" height=\"40\"><rect {q}/></svg>"),
        &format!("<g id=\"t\"><rect {q}/><rect width=\"50%\" height=\"10\" transform=\"scale(0)\"/></g>"),
        &format!("<g id=\"t\"><rect {q}/><g transform=\"matrix(1 0 0 0 0 0)\"><rect width=\"50%\" height=\"10\"/></g></g>"),
        &format!("<defs><rect id=\"r\" {q}/></defs><use id=\"t\" href=\"#r\" width=\"50%\" height=\"50%\"/>"),
        &format!("<g id=\"t\"><rect {q}/><svg x=\"10%\" width=\"0\" height=\"40\"/></g>"),
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    for body in &plain {
        assert_eq!(mark("", body).0, 0, "{body}");
    }
    // 表示の領域は参照先の最も近いもの：根（viewBox があればその大きさ）・入れ子の svg（viewBox があればその大きさ）・symbol の
    // 中の参照先。filter を使う側の表示の領域ではない
    let r = "<rect id=\"t\" width=\"50%\" height=\"50%\"/>";
    assert_eq!(mark("", r), (1, [64.0, 40.0]));
    assert_eq!(mark("viewBox=\"0 0 32 20\"", r), (1, [32.0, 20.0]));
    assert_eq!(mark("viewBox=\"5 5 128 20\" preserveAspectRatio=\"none\"", r), (1, [128.0, 20.0]));
    assert_eq!(mark("", &format!("<svg x=\"3\" y=\"2\" width=\"50\" height=\"30\">{r}</svg>")), (1, [50.0, 30.0]));
    assert_eq!(
        mark("", &format!("<svg width=\"50\" height=\"30\" viewBox=\"0 0 128 80\">{r}</svg>")),
        (1, [128.0, 80.0])
    );
    assert_eq!(
        mark("", &format!("<svg width=\"50\" height=\"30\"><g transform=\"scale(2)\">{r}</g></svg>")),
        (1, [50.0, 30.0])
    );
    // 参照先自身が入れ子の svg：基準はその外の表示の領域（中の % は参照先の中の領域で解いてから、外の領域の写しで拡大する）
    assert_eq!(
        mark("", "<svg id=\"t\" width=\"32\" height=\"50%\"><rect width=\"50%\" height=\"50%\"/></svg>"),
        (1, [64.0, 40.0])
    );
    // 描かれない入れ子の svg（大きさ 0 以下・幅か高さが 0 の viewBox）の中の参照先：基準は 0 以上にした width・height（幅と
    // 高さが正の viewBox があればその大きさ）。親の表示の領域ではない（Chrome と同じ。4 回目のレビュー）。基準の幅か高さが 0 なら
    // 型紙の `view` は 0 0（`image_map` はずらしだけ。中身の % は 0 と高さで解く：下の試験）
    for (attrs, view) in [
        ("width=\"0\" height=\"20\"", [0.0, 0.0]),
        ("width=\"-5\" height=\"20\"", [0.0, 0.0]),
        ("width=\"20\" height=\"0\"", [0.0, 0.0]),
        ("width=\"0\" height=\"0\"", [0.0, 0.0]),
        ("width=\"32\" height=\"20\" viewBox=\"0 0 0 10\"", [32.0, 20.0]),
        ("width=\"32\" height=\"20\" viewBox=\"0 0 10 0\"", [32.0, 20.0]),
        ("width=\"0\" height=\"20\" viewBox=\"0 0 128 80\"", [128.0, 80.0]),
        ("width=\"0\" height=\"20\" viewBox=\"0 0 0 10\"", [0.0, 0.0]),
        ("width=\"0\" height=\"20\" viewBox=\"0 0 0 10\" overflow=\"visible\"", [0.0, 0.0]),
        ("width=\"0\" height=\"20\" overflow=\"visible\"", [0.0, 0.0]),
        ("x=\"5\" y=\"3\" width=\"0%\" height=\"50%\"", [0.0, 0.0]),
    ] {
        assert_eq!(mark("", &format!("<svg {attrs}><defs>{r}</defs></svg>")), (1, view), "{attrs}");
    }
    // 描かれない svg の中の描く svg・描く svg の中の描かれない svg
    assert_eq!(
        mark(
            "",
            &format!("<svg width=\"0\" height=\"20\"><svg width=\"32\" height=\"20\"><defs>{r}</defs></svg></svg>")
        ),
        (1, [32.0, 20.0])
    );
    assert_eq!(
        mark(
            "",
            &format!("<svg width=\"32\" height=\"20\"><svg width=\"0\" height=\"20\"><defs>{r}</defs></svg></svg>")
        ),
        (1, [0.0, 0.0])
    );
}

/// 描かれない入れ子の svg（大きさ 0 以下・幅か高さが 0 の viewBox）の中の clipPath の中身の % の基準も、0 以上にした width・
/// height（幅と高さが正の viewBox があればその大きさ）で、親の表示の領域ではない（Chrome 158 の絵から測った：clipPath・mask・
/// pattern の 3 つとも同じ。M4 の単位 E1c の 4 回目のレビュー：たどる段の `viewport_of`）。clipPath の中身の矩形（x・y が 50%）の
/// 外接矩形を見る。
#[test]
fn unrendered_svg_viewports_resolve_template_percentages() {
    let clip_box = |attrs: &str| {
        let t = build_checked(&format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"64\" height=\"40\"><svg {attrs}><defs><clipPath id=\"c\"><rect x=\"50%\" y=\"50%\" width=\"10\" height=\"6\"/></clipPath></defs></svg><rect width=\"64\" height=\"40\" clip-path=\"url(#c)\"/></svg>"
        ));
        let m = t.templates.as_slice().iter().find(|m| m.kind == crate::tree::TEMPLATE_CLIP).copied().unwrap();
        let b = t.nodes.as_slice()[m.first as usize].bounds;
        [b.x0, b.y0]
    };
    for (attrs, origin) in [
        ("width=\"32\" height=\"20\"", [16.0, 10.0]),
        ("width=\"0\" height=\"20\"", [0.0, 10.0]),
        ("width=\"-5\" height=\"20\"", [0.0, 10.0]),
        ("width=\"20\" height=\"0\"", [10.0, 0.0]),
        ("width=\"32\" height=\"20\" viewBox=\"0 0 0 10\"", [16.0, 10.0]),
        ("width=\"0\" height=\"20\" viewBox=\"0 0 128 80\"", [64.0, 40.0]),
        ("width=\"0\" height=\"20\" overflow=\"visible\"", [0.0, 10.0]),
    ] {
        assert_eq!(clip_box(attrs), origin, "{attrs}");
    }
}

/// 上と同じ印の、数学の関数の中の %（Chrome 159 の絵で測った）：CSS の値は % の項があれば数え、`line` と `use`・入れ子の `svg` の属性は
/// 答えが % だけの式なら数え、`calc-size()` は 1 つ目の引数の % だけを数える。
#[test]
fn feimage_math_percent_marks() {
    let mark = |body: &str| {
        let src = format!(
            "<svg xmlns='http://www.w3.org/2000/svg' width='64' height='40'><filter id='g'><feImage href='#t'/></filter>\
             <defs><rect id='r' width='9' height='9'/></defs>{body}<rect width='5' height='5' filter='url(#g)'/></svg>"
        );
        let t = build_checked(&src);
        t.templates.as_slice().iter().find(|m| m.kind == crate::tree::TEMPLATE_IMAGE).unwrap().rel
    };
    let rect = |attrs: &str, css: &str| format!("<rect id='t' width='30' height='16' {attrs} style='{css}'/>");
    let line = |v: &str| format!("<line id='t' x1='{v}' x2='30' stroke='#000'/>");
    let used = |v: &str| format!("<g id='t'><use href='#r' x='{v}'/></g>");
    let inner = |v: &str| format!("<g id='t'><svg width='{v}' height='9'><rect width='9' height='9'/></svg></g>");
    for (body, want) in [
        (rect("x='calc(10% + 0px)'", ""), 1),
        (rect("x='min(10%,500px)'", ""), 1),
        (rect("x='calc(1px + 1em)'", ""), 0),
        (rect("", "y:calc(5% * 2)"), 1),
        (rect("", "rx:calc(5% + 2px)"), 1),
        (rect("", "cx:calc(5% + 2px)"), 0),
        (rect("", "width:calc-size(20%, size)"), 1),
        (rect("", "width:calc-size(calc(10% + 2px), size)"), 1),
        (rect("", "width:calc-size(calc-size(20%, size), size)"), 1),
        (rect("", "width:calc-size(20px, size + 10%)"), 0),
        (rect("", "width:calc-size(any, 20%)"), 0),
        (rect("", "width:calc-size(calc-size(20px, size + 10%), size)"), 0),
        (rect("", "stroke-width:calc(1px + 1%)"), 1),
        (rect("", "stroke-width:min(1px,1%)"), 1),
        (rect("", "stroke-width:calc(1px + 1px)"), 0),
        (rect("", "stroke-dasharray:calc(1px + 1%)"), 1),
        (rect("", "stroke-dasharray:calc(1px) 5%"), 1),
        (rect("", "stroke-dasharray:calc(1px)"), 0),
        (rect("", "stroke-dashoffset:calc(1px + 1%)"), 1),
        (rect("", "stroke-dashoffset:max(1px,1%)"), 1),
        (rect("", "stroke-dashoffset:calc(1px)"), 0),
        (line("calc(5% * 2)"), 1),
        (line("min(10%,20%)"), 1),
        (line("calc(10% * sign(5px))"), 1),
        (line("calc(10% * (3px / 3px))"), 1),
        (line("abs(10%)"), 1),
        (line("calc(10% + 0px)"), 0),
        (line("min(10%,500px)"), 0),
        (used("calc(10%)"), 1),
        (used("min(10%,500px)"), 0),
        (inner("calc(50%)"), 1),
        (inner("calc(50% + 1px)"), 0),
    ] {
        assert_eq!(mark(&body), want, "{body}");
    }
}

/// 要素を指す feImage の中身の写し（`tree::filter::image_map`。ADR-209 (1)(b)(e)）：% の長さのない参照先は部分領域の原点への
/// ずらし、ある参照先は表示の領域の矩形を部分領域へ写す拡大とずらし（軸ごと。部分領域が領域の外でもそのまま）。表示の領域が
/// 決まらなければずらしだけ。原点が有限でないか、拡大が正の有限の数でなければ None（何も描かない）。
#[test]
fn feimage_maps() {
    use crate::geom::Transform;
    use crate::tree::filter::image_map;
    let of = |body: &str| {
        let t = build_checked(&format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"64\" height=\"40\"><filter id=\"g\"><feImage href=\"#t\"/></filter>{body}<rect width=\"5\" height=\"5\" filter=\"url(#g)\"/></svg>"
        ));
        t.templates.as_slice().iter().find(|m| m.kind == crate::tree::TEMPLATE_IMAGE).copied().unwrap()
    };
    let (plain, rel) =
        (of("<rect id=\"t\" width=\"20\" height=\"10\"/>"), of("<rect id=\"t\" width=\"50%\" height=\"10\"/>"));
    let tr = |a: f64, d: f64, e: f64, f: f64| Some(Transform { a, b: 0.0, c: 0.0, d, e, f });
    assert_eq!(image_map([8.0, 6.0, 32.0, 20.0], &plain), tr(1.0, 1.0, 8.0, 6.0));
    assert_eq!(image_map([8.0, 6.0, 32.0, 20.0], &rel), tr(0.5, 0.5, 8.0, 6.0));
    assert_eq!(image_map([-16.5, 6.25, 128.0, 10.0], &rel), tr(2.0, 0.25, -16.5, 6.25));
    // % の長さのない参照先は、大きさ 0・負の部分領域でもずらすだけ（層の箱は部分領域で切られて空になる）
    assert_eq!(image_map([8.0, 6.0, 0.0, -3.0], &plain), tr(1.0, 1.0, 8.0, 6.0));
    // 表示の領域が決まらない（0）ならずらしだけ
    let mut loose = rel;
    loose.view = [0.0, 40.0];
    assert_eq!(image_map([8.0, 6.0, 32.0, 20.0], &loose), tr(1.0, 1.0, 8.0, 6.0));
    loose.view = [64.0, 0.0];
    assert_eq!(image_map([8.0, 6.0, 32.0, 20.0], &loose), tr(1.0, 1.0, 8.0, 6.0));
    // 何も描かない：大きさ 0・負・有限でない拡大、有限でない原点
    for sub in [
        [8.0, 6.0, 0.0, 20.0],
        [8.0, 6.0, 32.0, 0.0],
        [8.0, 6.0, -32.0, 20.0],
        [8.0, 6.0, 32.0, f64::INFINITY],
        [8.0, 6.0, f64::NAN, 20.0],
        [8.0, 6.0, 1e-320, 20.0 * f64::MIN_POSITIVE],
    ] {
        let got = image_map(sub, &rel);
        assert!(
            got.is_none() || got.is_some_and(|m| m.a > 0.0 && m.d > 0.0 && m.a.is_finite() && m.d.is_finite()),
            "{sub:?}"
        );
    }
    assert_eq!(image_map([8.0, 6.0, 0.0, 20.0], &rel), None);
    assert_eq!(image_map([8.0, 6.0, 32.0, 0.0], &rel), None);
    assert_eq!(image_map([8.0, 6.0, -32.0, 20.0], &rel), None);
    assert_eq!(image_map([8.0, 6.0, 32.0, f64::INFINITY], &rel), None);
    assert_eq!(image_map([8.0, 6.0, f64::NAN, 20.0], &rel), None);
    for t in [&plain, &rel] {
        assert_eq!(image_map([f64::NAN, 6.0, 32.0, 20.0], t), None);
        assert_eq!(image_map([8.0, f64::NEG_INFINITY, 32.0, 20.0], t), None);
    }
}

/// filter の並びの層と連鎖（M4 の単位 E1d。ADR-210 (2)(3)）：続く url の filter と、間・末の CSS の型紙は 1 つの層の区間
/// （使いは並びの順に続けて置き、頭が区間の数を持つ。[`OP_FILTER_BEGIN`](crate::tree::OP_FILTER_BEGIN) は頭を指す）。頭の色の
/// 関数だけの CSS の型紙は、α を変えないか次の url の型紙が SourceAlpha を読まなければ連鎖の頭に畳み、ほかの頭の CSS の型紙は
/// 別の層（後ろの層から積む）。並びに 2 つ以上あるときの、領域が空か解けない url の filter は飛ばす（先読みでも飛ばす）。全部を
/// 飛ばした並びの、描く命令が 1 つで不透明度 1 の群は層にしない。url 1 つだけなら飛ばさない。
#[test]
fn filter_lists_flatten_to_layers_and_chains() {
    use crate::tree::filter::FILTER_CSS;
    use crate::tree::{OP_FILTER_BEGIN as FB, OP_FILTER_END as FE, OP_PUSH};
    let region = "filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"9\"";
    let defs = format!(
        "<filter id=\"a\" {region} height=\"9\"><feOffset/></filter>\
         <filter id=\"h\" {region} height=\"9\"><feOffset in=\"SourceAlpha\"/></filter>\
         <filter id=\"z\" {region} height=\"0\"><feOffset/></filter><filter id=\"o\"><feOffset/></filter><filter id=\"e\"/>"
    );
    // 使いの並び（区間ごとに、型紙の種類（u は filter の要素、c は CSS の型紙）と区間の数。色の関数だけの層の頭は p を付ける）・
    // FB の指す使い・FE の数・層の数
    let shape = |list: &str, el: &str| -> (String, Vec<u32>, usize, usize) {
        let t = build_checked(&svg(&format!("{defs}<{el} style=\"filter: {list}\"/>")));
        let uses: Vec<String> = t
            .fuses
            .as_slice()
            .iter()
            .map(|u| {
                let k = if t.filters.as_slice()[u.def as usize].kind == FILTER_CSS { 'c' } else { 'u' };
                format!("{k}{}{}", u.segs, if u.pixel != 0 { "p" } else { "" })
            })
            .collect();
        let ops = &t.ops.as_slice()[..t.main_ops as usize];
        let begins = ops.iter().filter(|o| o.kind == FB).map(|o| o.a).collect();
        let count = |k: u8| ops.iter().filter(|o| o.kind == k).count();
        (uses.join(" "), begins, count(FE), count(OP_PUSH))
    };
    let rect = "rect width=\"5\" height=\"5\"";
    for (list, uses, begins) in [
        ("url(#a)", "u1", vec![0u32]),
        ("url(#a) url(#a)", "u2 u0", vec![0]),
        ("url(#a) url(#h) url(#a)", "u3 u0 u0", vec![0]),
        // 間と末の CSS の関数は連鎖の区間、頭の色の関数は次の url の頭に畳む
        ("invert(1) url(#a) blur(2px) url(#h) opacity(.5)", "c5 u0 c0 u0 c0", vec![0]),
        ("opacity(.5) url(#a)", "c2 u0", vec![0]),
        ("invert(1) url(#h)", "c2 u0", vec![0]),
        ("invert(1)", "c1p", vec![0]),
        // 畳まない頭の CSS の関数は別の層（後ろの層から積む）
        ("blur(2px) url(#a) url(#a)", "c1 u2 u0", vec![1, 0]),
        ("opacity(.5) url(#h)", "c1p u1", vec![1, 0]),
        // 飛ばす filter：領域が空（木を作る段は使いを残す）・プリミティブなしと引けないもの（木を作る段が除く）
        ("url(#z) url(#a)", "u1", vec![0]),
        ("url(#a) url(#z) url(#e) url(#nope) url(#a)", "u2 u0", vec![0]),
        ("invert(1) url(#z) url(#a)", "c2 u0", vec![0]),
        ("url(#a) url(#z) blur(1px) url(#z)", "u2 c0", vec![0]),
        // 飛ばす filter を挟んだ頭の CSS の関数は 2 つの型紙になる：同じ層の区間にする（書かなかった並びの 1 つの型紙と同じ絵。
        // 1 回目のレビューの重大）。色の関数だけの層は画素ごと、url の filter を畳むかは続きの全体で決める
        ("invert(1) url(#z) invert(1)", "c2p c0", vec![0]),
        ("invert(1) url(#z) blur(1px)", "c2 c0", vec![0]),
        ("invert(1) url(#z) blur(1px) url(#z) invert(1)", "c3 c0 c0", vec![0]),
        ("saturate(2) url(#z) invert(1) url(#a)", "c3 c0 u0", vec![0]),
        ("saturate(2) url(#z) invert(1) url(#h)", "c3 c0 u0", vec![0]),
        ("opacity(.5) url(#z) invert(1) url(#a)", "c3 c0 u0", vec![0]),
        ("opacity(.5) url(#z) invert(1) url(#h)", "c2p c0 u1", vec![2, 0]),
        ("invert(1) url(#z) opacity(.5) url(#h)", "c2p c0 u1", vec![2, 0]),
        ("blur(1px) url(#z) invert(1) url(#a)", "c2 c0 u1", vec![2, 0]),
        ("invert(1) url(#z) blur(1px) url(#a) invert(1)", "c2 c0 u2 c0", vec![2, 0]),
        // url 1 つだけなら飛ばさない（幾何が空を返して要素を描かない）
        ("url(#z)", "u1", vec![0]),
    ] {
        let (u, b, ends, layers) = shape(list, rect);
        assert_eq!((u.as_str(), &b), (uses, &begins), "{list}");
        assert_eq!((ends, layers), (begins.len(), 1), "{list}");
    }
    // 全部を飛ばした並び：描く命令が 1 つで不透明度 1 なら層にしない。不透明度が 1 未満か、塗りと線なら層のまま（使いはない）
    assert_eq!(shape("url(#z) url(#z)", rect), (String::new(), vec![], 0, 0));
    assert_eq!(shape("url(#z) url(#z)", &format!("{rect} opacity=\".5\"")), (String::new(), vec![], 0, 1));
    assert_eq!(shape("url(#z) url(#z)", &format!("{rect} stroke=\"#000\"")), (String::new(), vec![], 0, 1));
    // 効く filter のある群は畳まない
    assert_eq!(shape("url(#z) url(#a)", &format!("{rect} opacity=\".5\"")).3, 1);
    // pattern の中身と feImage の参照先の中身では、不透明度が 1 未満でも畳む（Chrome は filter のない群と同じ絵）。mask・marker の
    // 中身と use の影の木は描く木と同じく層のまま（表示の並びの全体の層の数で見る。1 回目のレビュー）
    let pushes = |body: &str| {
        let t = build_checked(&svg(&format!("{defs}{body}")));
        (t.ops.as_slice().iter().filter(|o| o.kind == OP_PUSH).count(), t.fuses.len())
    };
    let faded = |list: &str| format!("<{rect} id=\"t\" opacity=\".5\" style=\"filter: {list}\"/>");
    let big = "<rect width=\"50\" height=\"50\"";
    let counts = |list: &str| {
        let e = faded(list);
        [
            format!("<pattern id=\"p\" width=\"9\" height=\"9\" patternUnits=\"userSpaceOnUse\">{e}</pattern>{big} fill=\"url(#p)\"/>"),
            format!("<defs>{e}</defs><filter id=\"fi\" {region} height=\"9\"><feImage href=\"#t\"/></filter>{big} filter=\"url(#fi)\"/>"),
            format!("<mask id=\"m\">{e}</mask>{big} mask=\"url(#m)\"/>"),
            format!("<marker id=\"mk\">{e}</marker><path d=\"M1 1h5\" marker-end=\"url(#mk)\"/>"),
            format!("<defs>{e}</defs><use href=\"#t\"/>"),
        ]
        .map(|body| pushes(&body))
    };
    // （層の数, filter の使いの数）：filter なし・全部を飛ばす並び・効く filter の残る並び
    let (plain, skipped, live) = (counts("none"), counts("url(#z) url(#z)"), counts("url(#z) url(#a)"));
    for (k, name) in ["pattern", "feImage", "mask", "marker", "use"].iter().enumerate() {
        let layer = usize::from(k >= 2);
        assert_eq!(skipped[k], (plain[k].0 + layer, plain[k].1), "{name}");
        // 効く filter が残れば、使いが 1 つ増える（層は filter の層。pattern と feImage の中身でも畳まない）
        assert_eq!(live[k].1, plain[k].1 + 1, "{name}");
        assert!(live[k].0 >= skipped[k].0, "{name}");
    }
    // 外接矩形の幅が 0 の線：objectBoundingBox の領域の filter は解けない
    let line = "line x1=\"2\" y1=\"1\" x2=\"2\" y2=\"8\" stroke=\"#000\"";
    assert_eq!(shape("url(#o) url(#a)", line).0, "u1");
    assert_eq!(shape("url(#o) url(#o)", line), (String::new(), vec![], 0, 0));
    assert_eq!(shape("url(#o)", line).0, "u1");
    assert_eq!(shape("url(#o) url(#a)", rect).0, "u2 u0");
}

/// 絵の文脈（pattern の中身と feImage の参照先の中身）の 2 度の畳み（M4 の単位 E1d の 2 回目のレビューの重大。ADR-210 (3)(c)）：
/// 「層・描く命令 1 つ・層を下ろす」の並びを、1 つの描く命令の鎖で 2 度まで畳む。鎖は外から内へ：`G.x` は不透明度 x の filter の
/// ない群、`F1`・`F.x` は効く filter の残らない（飛ばすだけの）filter の群。
/// - 1 度目（いちばん内の層）：`G` は実数で掛ける（描く木と同じ）。`F1` は層を外すだけ。いちばん内の `F.x` は 8 ビットで掛け、
///   その外の群は畳まない
/// - 2 度目（その外の層）：`G` は 8 ビットで掛ける（[`fold_alpha8`](crate::tree::fold_alpha8)）。`F1` は外すだけ。`F.x` は層のまま
/// - 3 つ目からの層は残る。中が実数で畳んだ群のときの filter のない群は今のまま層にする（Chrome は 8 ビットで畳む：filter に
///   関わらない前からの差。申し送り）
///
/// 描く木・mask の中身・use の影の木は 1 度だけ（不透明度つきの飛ばすだけの filter の群は層のまま）。譲る表示の領域の切り取りの
/// 残る入れ子の svg は畳まない。変形を挟む群・塗りと線の葉も畳まない。
#[test]
fn picture_contexts_fold_dead_filter_groups_twice() {
    use crate::tree::{OP_PUSH, fold_alpha8};
    let defs = "<filter id=\"z\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"9\" height=\"0\"><feOffset/></filter>\
                <filter id=\"a\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"9\" height=\"9\"><feOffset/></filter>\
                <clipPath id=\"c\"><rect width=\"4\" height=\"4\"/></clipPath>\
                <mask id=\"mm\"><rect width=\"4\" height=\"4\" fill=\"#fff\"/></mask>\
                <mask id=\"dn\" style=\"display:none\"><rect width=\"4\" height=\"4\" fill=\"#fff\"/></mask>";
    let leaf = "<rect width=\"5\" height=\"5\" fill=\"#c63\"/>";
    // 鎖を外から内へ並べた群（`F` は全部を飛ばす並び、`A` は効く filter の残る並び、`T` は変形つきの飛ばすだけの filter の群）
    let chain = |spec: &str, leaf: &str| {
        spec.split_whitespace().rev().fold(leaf.to_string(), |inner, k| {
            let (kind, op) = k.split_at(1);
            let op = if op == "1" { String::new() } else { format!(" opacity=\"{op}\"") };
            let extra = match kind {
                "F" => " filter=\"url(#z) url(#z)\"",
                "A" => " filter=\"url(#z) url(#a)\"",
                "T" => " transform=\"translate(1)\" filter=\"url(#z) url(#z)\"",
                // clip-path つき：filter のない群・飛ばすだけの filter の群・引けない clip-path の群、mask つきの群
                "K" => " clip-path=\"url(#c)\"",
                "L" => " clip-path=\"url(#c)\" filter=\"url(#z) url(#z)\"",
                "X" => " clip-path=\"url(#nope)\"",
                "M" => " mask=\"url(#mm)\"",
                // 引けない url の mask：filter のない群（`D`）・飛ばすだけの filter の群（`N`。`W` は種類の違う参照先）
                "D" => " mask=\"url(#nope)\"",
                "N" => " mask=\"url(#nope)\" filter=\"url(#z) url(#z)\"",
                "W" => " mask=\"url(#c)\" filter=\"url(#z) url(#z)\"",
                // display: none の mask（木の終わりに型紙にならずに外れる）と飛ばすだけの filter の群
                "H" => " mask=\"url(#dn)\" filter=\"url(#z) url(#z)\"",
                // 種類の違う参照先の clip-path と飛ばすだけの filter の群（書かなかったのと同じ）
                "Y" => " clip-path=\"url(#mm)\" filter=\"url(#z) url(#z)\"",
                _ => "",
            };
            format!("<g{op}{extra}>{inner}</g>")
        })
    };
    // 文脈：pattern の中身・feImage の参照先の中身・描く木・mask の中身・use の影の木・marker の中身
    let wrap = |ctx: usize, e: &str| match ctx {
        0 => format!(
            "<pattern id=\"p\" width=\"9\" height=\"9\" patternUnits=\"userSpaceOnUse\">{e}</pattern><rect width=\"50\" height=\"50\" fill=\"url(#p)\"/>"
        ),
        1 => format!(
            "<defs><g id=\"u\">{e}</g></defs><filter id=\"fi\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"9\" height=\"9\"><feImage href=\"#u\"/></filter><rect width=\"50\" height=\"50\" filter=\"url(#fi)\"/>"
        ),
        2 => e.to_string(),
        3 => format!("<mask id=\"m\">{e}</mask><rect width=\"50\" height=\"50\" mask=\"url(#m)\"/>"),
        4 => format!("<defs><g id=\"u\">{e}</g></defs><use href=\"#u\"/>"),
        _ => format!(
            "<marker id=\"mk\" markerWidth=\"9\" markerHeight=\"9\" markerUnits=\"userSpaceOnUse\">{e}</marker><path d=\"M10 10h20\" fill=\"none\" stroke=\"#000\" marker-start=\"url(#mk)\"/>"
        ),
    };
    // 葉（塗りが #c63 の節）の塗りの α と、0 でない不透明度の層の並び（表示の並びの順。feImage の参照先の外の層・mask の層は
    // 文脈ごとの基準 `base` との差で見る）
    let shape = |ctx: usize, e: &str| -> (f64, Vec<f64>) {
        let t = build_checked(&svg(&format!("{defs}{}", wrap(ctx, e))));
        let a: Vec<f64> =
            t.nodes.as_slice().iter().filter(|n| n.fill[0] == 204.0 && n.fill[1] == 102.0).map(|n| n.fill[3]).collect();
        // pattern の中身の節は、型紙の節の並びに 2 度載る（同じ値）
        assert!(!a.is_empty() && a.iter().all(|v| *v == a[0]), "{e}：{a:?}");
        let layers = t
            .ops
            .as_slice()
            .iter()
            .filter(|o| o.kind == OP_PUSH)
            .map(|o| t.groups.as_slice()[o.a as usize].opacity)
            .collect();
        (a[0], layers)
    };
    // 葉の α と、残る層の不透明度の並び
    type Folded = (f64, &'static [f64]);
    let q = |draw: f64, layer: f64| f64::from(fold_alpha8(draw, layer)) / 255.0;
    assert!(q(1.0, 0.7) != 0.7 && q(1.0, 0.8) == 0.8 && q(1.0, 0.6) == 0.6);
    for ctx in 0..6 {
        let picture = ctx < 2;
        let base = shape(ctx, leaf).1;
        // （鎖, 絵の文脈の葉の α と残る層, ほかの文脈の葉の α と残る層）
        let cases: Vec<(&str, Folded, Folded)> = vec![
            ("G.7", (0.7, &[]), (0.7, &[])),
            ("F1", (1.0, &[]), (1.0, &[])),
            // 1 度目：いちばん内の飛ばすだけの filter の群。不透明度つきは絵の文脈だけ 8 ビットで畳む
            ("F.7", (q(1.0, 0.7), &[]), (1.0, &[0.7])),
            ("F.5", (q(1.0, 0.5), &[]), (1.0, &[0.5])),
            // 2 度目：外の filter のない群は 8 ビット、不透明度 1 の飛ばすだけの filter の群は外すだけ
            ("G.7 F1", (q(1.0, 0.7), &[]), (1.0, &[0.7])),
            ("G.8 F1", (0.8, &[]), (1.0, &[0.8])),
            ("F1 G.7", (0.7, &[]), (0.7, &[1.0])),
            ("F1 G.6", (0.6, &[]), (0.6, &[1.0])),
            ("F1 F1", (1.0, &[]), (1.0, &[1.0])),
            // 2 度目でも畳まない：不透明度つきの飛ばすだけの filter の群
            ("F.8 F1", (1.0, &[0.8]), (1.0, &[0.8])),
            ("F.8 G.6", (0.6, &[0.8]), (0.6, &[0.8])),
            // いちばん内が不透明度つきの飛ばすだけの filter の群なら、その外は畳まない
            ("G.8 F.6", (q(1.0, 0.6), &[0.8]), (1.0, &[0.8, 0.6])),
            ("F1 F.6", (q(1.0, 0.6), &[1.0]), (1.0, &[1.0, 0.6])),
            ("F1 F.7", (q(1.0, 0.7), &[1.0]), (1.0, &[1.0, 0.7])),
            // 3 つ目からの層は残る
            ("F1 F1 F1", (1.0, &[1.0]), (1.0, &[1.0, 1.0])),
            ("G.8 F1 F1", (1.0, &[0.8]), (1.0, &[0.8, 1.0])),
            ("G.8 G.7 F1", (q(1.0, 0.7), &[0.8]), (1.0, &[0.8, 0.7])),
            ("G.8 F1 G.6", (0.6, &[0.8]), (0.6, &[0.8, 1.0])),
            ("F1 F1 G.6", (0.6, &[1.0]), (0.6, &[1.0, 1.0])),
            ("G.7 F1 F.5", (q(1.0, 0.5), &[0.7, 1.0]), (1.0, &[0.7, 1.0, 0.5])),
            ("G.8 G.7 F1 G.6", (0.6, &[0.8, 0.7]), (0.6, &[0.8, 0.7, 1.0])),
            // filter のない入れ子の群だけの鎖は今のまま（1 度だけ。Chrome は 2 度目を 8 ビットで畳む：申し送り）
            ("G.8 G.6", (0.6, &[0.8]), (0.6, &[0.8])),
            // 効く filter の残る群は畳まず、外の群も畳まない（filter の層）
            ("G.8 A1", (1.0, &[0.8, 1.0]), (1.0, &[0.8, 1.0])),
            ("A1 G.6", (0.6, &[1.0]), (0.6, &[1.0])),
            // 群の中身の座標系から節までに変形があれば畳まない：変形つきの飛ばすだけの filter の群そのものは畳む（外す）が、
            // その外の不透明度の群は層のまま（Chrome も同じ）
            ("T1", (1.0, &[]), (1.0, &[])),
            ("G.8 T1", (1.0, &[0.8]), (1.0, &[0.8])),
            // clip-path つきの群（`K` は filter のない群、`L` は飛ばすだけの filter の群。3 回目のレビューの重大）：2 度目の畳みは
            // 切り取りの内側で畳む（切り取りは残る）
            ("K.7", (0.7, &[]), (0.7, &[])),
            ("L1", (1.0, &[]), (1.0, &[])),
            ("L.7", (q(1.0, 0.7), &[]), (1.0, &[0.7])),
            ("K.7 F1", (q(1.0, 0.7), &[]), (1.0, &[0.7])),
            ("L1 G.7", (0.7, &[]), (0.7, &[1.0])),
            ("L1 F1", (1.0, &[]), (1.0, &[1.0])),
            ("K1 F1", (1.0, &[]), (1.0, &[])),
            ("K.8 F.7", (q(1.0, 0.7), &[0.8]), (1.0, &[0.8, 0.7])),
            ("L.7 F1", (1.0, &[0.7]), (1.0, &[0.7])),
            // 1 度目に畳んだ群が clip-path つきなら、外の群は畳まない（切り取りを挟んだ並び）
            ("G.7 K1 F1", (1.0, &[0.7]), (1.0, &[0.7])),
            ("G.8 L1", (1.0, &[0.8]), (1.0, &[0.8])),
            ("F1 K.7", (0.7, &[1.0]), (0.7, &[1.0])),
            ("F1 L1", (1.0, &[1.0]), (1.0, &[1.0])),
            // mask つきの群（`M`）は畳まない
            ("M.7 F1", (1.0, &[0.7]), (1.0, &[0.7])),
            // 引けない url の clip-path（`X`）は書かなかったのと同じ
            ("X.7 F1", (q(1.0, 0.7), &[]), (1.0, &[0.7])),
            ("F1 X.7", (0.7, &[]), (0.7, &[1.0])),
            ("G.7 X1 F1", (q(1.0, 0.7), &[]), (1.0, &[0.7])),
            ("Y1 G.7", (0.7, &[]), (0.7, &[1.0])),
            ("G.7 Y1", (q(1.0, 0.7), &[]), (1.0, &[0.7])),
            // filter のない入れ子だけの鎖は clip-path つきでも今のまま
            ("K.7 G.6", (0.6, &[0.7]), (0.6, &[0.7])),
            ("X.7 G.6", (0.6, &[0.7]), (0.6, &[0.7])),
            // 引けない url の mask（4 回目のレビューの重大）：filter のない不透明度の群（`D`）では書かなかったのと同じ
            ("D.7 F1", (q(1.0, 0.7), &[]), (1.0, &[0.7])),
            ("F1 D.7", (0.7, &[]), (0.7, &[1.0])),
            // 飛ばすだけの filter の群（`N`・`W`）では Chrome が層をもう 1 つ作る（飛ばすだけの filter の群 2 つと同じ）：
            // 絵の文脈のいちばん内でだけ層がなくなり、その外は畳まない。1 度だけ畳む文脈では層が 1 つ残る
            ("N1", (1.0, &[]), (1.0, &[1.0])),
            ("W1", (1.0, &[]), (1.0, &[1.0])),
            ("G.7 N1", (1.0, &[0.7]), (1.0, &[0.7, 1.0])),
            ("G.7 W1", (1.0, &[0.7]), (1.0, &[0.7, 1.0])),
            ("K.7 N1", (1.0, &[0.7]), (1.0, &[0.7, 1.0])),
            ("F1 N1", (1.0, &[1.0]), (1.0, &[1.0, 1.0])),
            ("N1 N1", (1.0, &[1.0]), (1.0, &[1.0, 1.0])),
            // 2 度目には畳まない（中が α に畳んだ群でも、外した層でも）
            ("N1 G.7", (0.7, &[1.0]), (0.7, &[1.0])),
            ("W1 G.7", (0.7, &[1.0]), (0.7, &[1.0])),
            ("N1 F1", (1.0, &[1.0]), (1.0, &[1.0])),
            ("N1 X1 F1", (1.0, &[1.0]), (1.0, &[1.0])),
            // 不透明度つきは不透明度つきの飛ばすだけの filter の群と同じ（mask と不透明度の層は 1 つ）
            ("N.7", (q(1.0, 0.7), &[]), (1.0, &[0.7])),
            ("G.8 N.7", (q(1.0, 0.7), &[0.8]), (1.0, &[0.8, 0.7])),
            ("N.8 F1", (1.0, &[0.8]), (1.0, &[0.8])),
            // display: none の mask（木の終わりに外れる）も、引けない url の mask と同じ
            ("H1", (1.0, &[]), (1.0, &[1.0])),
            ("G.7 H1", (1.0, &[0.7]), (1.0, &[0.7, 1.0])),
            ("H1 G.7", (0.7, &[1.0]), (0.7, &[1.0])),
            ("H1 F1", (1.0, &[1.0]), (1.0, &[1.0])),
        ];
        assert_eq!(cases.len(), 67);
        for (spec, pic, other) in cases {
            let (alpha, layers) = if picture { pic } else { other };
            let (a, l) = shape(ctx, &chain(spec, leaf));
            let want: Vec<f64> = base.iter().chain(layers).copied().collect();
            // 文脈そのものの層（feImage を使う要素の filter の層・mask を使う要素の層）を除いた並びで比べる
            let mut rest = l.clone();
            for b in &base {
                if let Some(k) = rest.iter().position(|v| v == b) {
                    let _ = rest.remove(k);
                }
            }
            assert_eq!((a, l.len()), (alpha, want.len()), "文脈 {ctx}：{spec}（層 {l:?}）");
            assert_eq!(rest, layers, "文脈 {ctx}：{spec}（基準 {base:?}・層 {l:?}）");
        }
        // 飛ばすだけの filter を要素に直に付けた形は、不透明度 1 の飛ばすだけの filter の群と同じ
        let direct = |outer: &str, attr: &str| {
            let e = format!("<rect width=\"5\" height=\"5\" fill=\"#c63\" filter=\"url(#z) url(#z)\" {attr}/>");
            shape(ctx, &chain(outer, &e))
        };
        let n = base.len();
        assert_eq!(direct("G.8", "").0, if picture { 0.8 } else { 1.0 }, "文脈 {ctx}");
        assert_eq!(direct("G.8", "").1.len(), n + usize::from(!picture), "文脈 {ctx}");
        assert_eq!(direct("G.7", "").0, if picture { q(1.0, 0.7) } else { 1.0 }, "文脈 {ctx}");
        assert_eq!(direct("", "opacity=\".7\"").0, if picture { q(1.0, 0.7) } else { 1.0 }, "文脈 {ctx}");
        // 輪で切った clip-path・mask つきの要素（clipPath・mask の中の use が要素そのものを指す。4・5 回目のレビュー）：Chrome は
        // 畳めない層を残すので、飛ばすだけの filter つきの要素と不透明度つきの要素は、書かなかったのと同じに数えない。飛ばす
        // だけの filter つきは、どの文脈でも層のままで、その外も畳まない。filter のない不透明度つきのものは 1 度目に α へ畳むが、
        // その外の飛ばすだけの filter の群は層のまま。filter のない不透明度 1 のものは素通し（ADR-123 (7)）で、その外の飛ばす
        // だけの filter の群は書かなかったのと同じに畳まれる（Chrome は層を残す：前からの差。ADR-210 (4)(j)。7 回目のレビュー）
        let zz = "filter=\"url(#z) url(#z)\"";
        let zz7 = "filter=\"url(#z) url(#z)\" opacity=\".7\"";
        // 文脈そのものの層を除いた、残る層の不透明度の並び（表示の並びの順）
        let extra = |l: Vec<f64>| {
            let mut rest = l;
            for b in &base {
                if let Some(k) = rest.iter().position(|v| v == b) {
                    let _ = rest.remove(k);
                }
            }
            rest
        };
        for (tag, attr) in [("clipPath", "clip-path"), ("mask", "mask")] {
            // `kids` は輪の use のほかの子：Chrome は戻る参照だけを切って残りをマスクの型の clip・mask として掛ける。sumie は
            // 参照ごと切る（ADR-123 (7)）ので、ほかの子があっても層の並びは同じ（層の左上の既知の差：ADR-210 (4)(j)。6 回目の
            // レビュー）
            for kids in ["", "<rect x=\"-1\" y=\"-1\" width=\"9\" height=\"9\" fill=\"#fff\"/>"] {
                let looped = |outer: &str, more: &str| {
                    let e = format!(
                        "<{tag} id=\"cy\"><use href=\"#yy\"/>{kids}</{tag}><rect id=\"yy\" width=\"5\" height=\"5\" fill=\"#c63\" {attr}=\"url(#cy)\" {more}/>"
                    );
                    let (a, l) = shape(ctx, &chain(outer, &e));
                    (a, extra(l))
                };
                let at = format!("文脈 {ctx} {tag} {kids}");
                assert_eq!(looped("", zz), (1.0, vec![1.0]), "{at}");
                assert_eq!(looped("G.7", zz), (1.0, vec![0.7, 1.0]), "{at}");
                assert_eq!(looped("F1", zz), (1.0, vec![1.0, 1.0]), "{at}");
                assert_eq!(looped("F1", "opacity=\".7\""), (0.7, vec![1.0]), "{at}");
                assert_eq!(looped("G.8", "opacity=\".7\""), (0.7, vec![0.8]), "{at}");
                assert_eq!(looped("F1", ""), (1.0, vec![]), "{at}");
                // 同じ要素に不透明度も書いた飛ばすだけの filter の要素：絵の文脈でも 8 ビットの α に畳まず、不透明度つきの層の
                // まま（5 回目のレビューの直しで変わった形。Chrome の行は feImage の参照先の `image-f7-loop-clip-wide`・
                // `image-f7-loop-mask-wide`）
                assert_eq!(looped("", zz7), (1.0, vec![0.7]), "{at}");
                assert_eq!(looped("G.8", zz7), (1.0, vec![0.8, 0.7]), "{at}");
                assert_eq!(looped("F1", zz7), (1.0, vec![1.0, 0.7]), "{at}");
            }
            // 同じ要素の効く mask・clip-path とまぜた形：輪の clip-path ＋ 効く mask は、輪のない同じ形と同じ並び。輪の mask ＋
            // 効く clip-path は、どの文脈でも層のまま（輪のない同じ形は、どの文脈でも 1 度目の畳みが切り取りの内側で層を外す）
            let mixed = |more: &str| {
                let e = format!(
                    "<{tag} id=\"cy\"><use href=\"#yy\"/></{tag}><rect id=\"yy\" width=\"5\" height=\"5\" fill=\"#c63\" {attr}=\"url(#cy)\" {zz} {more}/>"
                );
                let (a, l) = shape(ctx, &e);
                (a, extra(l))
            };
            let alone = |more: &str| {
                let (a, l) = shape(ctx, &format!("<rect width=\"5\" height=\"5\" fill=\"#c63\" {zz} {more}/>"));
                (a, extra(l))
            };
            if attr == "mask" {
                assert_eq!(mixed("clip-path=\"url(#c)\""), (1.0, vec![1.0]), "文脈 {ctx}");
                assert_eq!(alone("clip-path=\"url(#c)\""), (1.0, vec![]), "文脈 {ctx}");
            } else {
                assert_eq!(mixed("mask=\"url(#mm)\""), alone("mask=\"url(#mm)\""), "文脈 {ctx}");
                assert_eq!(mixed("mask=\"url(#mm)\"").0, 1.0, "文脈 {ctx}");
            }
        }
        // 葉の α が 1 でない単色：8 ビットの畳みは「葉の α を 8 ビットにしたもの × 層の不透明度の 8 ビット」
        let (a, l) = direct("", "fill-opacity=\".9\" opacity=\".7\"");
        assert_eq!((a, l.len()), if picture { (q(0.9, 0.7), n) } else { (0.9, n + 1) }, "文脈 {ctx}");
        // 塗りと線の葉は畳まない（描く命令が 2 つ）
        let (a, l) = direct("G.8", "stroke=\"#036\"");
        assert_eq!((a, l.len()), (1.0, n + 2), "文脈 {ctx}");
        // 飛ばすだけの filter の並びを持つ入れ子の svg は、譲る表示の領域の切り取りが残るので外の群を畳まない（層のまま）
        let nested = "<svg width=\"6\" height=\"6\" filter=\"url(#z) url(#z)\"><rect width=\"5\" height=\"5\" fill=\"#c63\"/></svg>";
        let (a, l) = shape(ctx, &chain("G.8", nested));
        assert_eq!(a, 1.0, "文脈 {ctx}");
        assert!(l.contains(&0.8), "文脈 {ctx}：{l:?}");
        // 線だけの葉：線の α に掛かる
        let line = "<path d=\"M0 2h5\" fill=\"none\" stroke=\"#c63\" stroke-width=\"2\" stroke-opacity=\".9\"/>";
        let stroke = |spec: &str| {
            let t = build_checked(&svg(&format!("{defs}{}", wrap(ctx, &chain(spec, line)))));
            let a: Vec<f64> = t.nodes.as_slice().iter().filter(|n| n.stroke[0] == 204.0).map(|n| n.stroke[3]).collect();
            assert!(!a.is_empty() && a.iter().all(|v| *v == a[0]), "{spec}：{a:?}");
            a[0]
        };
        assert_eq!(stroke("F1 G.7"), 0.9 * 0.7, "文脈 {ctx}");
        assert_eq!(stroke("F.7"), if picture { q(0.9, 0.7) } else { 0.9 }, "文脈 {ctx}");
        assert_eq!(stroke("G.7 F1"), if picture { q(0.9, 0.7) } else { 0.9 }, "文脈 {ctx}");
        assert_eq!(stroke("K.7 F1"), if picture { q(0.9, 0.7) } else { 0.9 }, "文脈 {ctx}");
        // グラデーションと pattern の塗りの葉（fill-opacity .45）：計画は塗りの不透明度を 8 ビット（115）にして「節の α ÷ 塗りの
        // 不透明度」を実数で掛けるので、8 ビットの畳みの値（115 × 179 → 81）に戻る節の α を置く
        let paints = "<linearGradient id=\"gr\"><stop offset=\"0\" stop-color=\"#f40\"/><stop offset=\"1\" stop-color=\"#14f\"/></linearGradient>\
                      <pattern id=\"pp\" width=\"2\" height=\"2\" patternUnits=\"userSpaceOnUse\"><rect width=\"1\" height=\"1\" fill=\"#00f\"/></pattern>";
        for paint in ["gr", "pp"] {
            let leaf = format!("<rect width=\"5\" height=\"5\" fill=\"url(#{paint})\" fill-opacity=\".45\"/>");
            let painted = |spec: &str| {
                let t = build_checked(&svg(&format!("{defs}{paints}{}", wrap(ctx, &chain(spec, &leaf)))));
                let a: Vec<f64> = t
                    .nodes
                    .as_slice()
                    .iter()
                    .filter(|n| n.paints[0] != crate::tree::NO_PAINT && n.bounds.x1 - n.bounds.x0 == 5.0)
                    .map(|n| n.fill[3])
                    .collect();
                assert!(!a.is_empty() && a.iter().all(|v| *v == a[0]), "{paint} {spec}：{a:?}");
                a[0]
            };
            assert_eq!(fold_alpha8(115.0 / 255.0, 0.7), 81);
            let folded = 0.45 * (81.0 / 115.0);
            assert_eq!(painted(""), 0.45, "文脈 {ctx} {paint}");
            assert_eq!(painted("F1 G.7"), 0.45 * 0.7, "文脈 {ctx} {paint}");
            assert_eq!(painted("F.7"), if picture { folded } else { 0.45 }, "文脈 {ctx} {paint}");
            assert_eq!(painted("G.7 F1"), if picture { folded } else { 0.45 }, "文脈 {ctx} {paint}");
        }
    }
}

/// 8 ビットの畳みを節の α に掛ける式（`fold_second`）：単色と文脈の塗り（記録なし）は節の α にそのまま、グラデーションと
/// pattern の塗りは「8 ビットの塗りの不透明度 × 先に実数で畳んだ分」に掛けて計画の式で戻る値、画像は塗りの不透明度を 8 ビットに
/// しない。塗りの不透明度が 0 か 8 ビットで 0 になるものは触れない（描かれない）。値はいつも有限で 0〜1。
#[test]
fn fold_second_scales_by_the_paint_kind() {
    use crate::tree::flat::fold_second;
    use crate::tree::{GRAD_IMAGE, GRAD_LINEAR, GRAD_PATTERN, PaintRec, fold_alpha8};
    let rec = |kind: u8, opacity: f64| PaintRec {
        to_node: crate::geom::Transform::IDENTITY,
        geom: [0.0; 6],
        stops: [0; 2],
        kind,
        spread: 0,
        linear_rgb: 0,
        pad: [0; 5],
        opacity,
        tile: [0.0; 2],
    };
    let q = |draw: f64, layer: f64| f64::from(fold_alpha8(draw, layer));
    // 記録なし
    assert_eq!(fold_second(1.0, 0.7, None), 179.0 / 255.0);
    assert_eq!(fold_second(0.9, 0.7, None), q(0.9, 0.7) / 255.0);
    for kind in [GRAD_LINEAR, GRAD_PATTERN] {
        // 塗りの不透明度 1：同じ値の実数の畳みと同じ節になるのは、8 ビットにちょうど乗る不透明度のとき
        assert_eq!(fold_second(1.0, 0.8, Some(&rec(kind, 1.0))), 0.8);
        assert_eq!(fold_second(1.0, 0.7, Some(&rec(kind, 1.0))), 179.0 / 255.0);
        // 塗りの不透明度 .45（8 ビットで 115）
        assert_eq!(fold_second(0.45, 0.7, Some(&rec(kind, 0.45))), 0.45 * (81.0 / 115.0));
        // 先に実数で .6 を畳んだ節（節の α ＝ .45 × .6）：描く命令の α は 115/255 × .6
        let prior = 0.45 * 0.6;
        let got = fold_second(prior, 0.8, Some(&rec(kind, 0.45)));
        assert_eq!(got, 0.45 * (q(115.0 / 255.0 * (prior / 0.45), 0.8) / 115.0));
        assert!(got > 0.0 && got < prior);
        // 塗りの不透明度が 0・8 ビットで 0：触れない
        assert_eq!(fold_second(0.0, 0.7, Some(&rec(kind, 0.0))), 0.0);
        assert_eq!(fold_second(0.001, 0.7, Some(&rec(kind, 0.001))), 0.001);
    }
    // 画像：塗りの不透明度を 8 ビットにしない
    assert_eq!(fold_second(0.45, 0.7, Some(&rec(GRAD_IMAGE, 0.45))), 0.45 * (179.0 / 255.0));
    assert_eq!(fold_second(1.0, 0.7, Some(&rec(GRAD_IMAGE, 1.0))), 179.0 / 255.0);
    // どの入力でも有限で 0〜1（塗りの不透明度と節の α が食い違っても）
    for kind in [GRAD_LINEAR, GRAD_PATTERN, GRAD_IMAGE] {
        for fo in [0.0, 1e-9, 0.002, 0.3, 1.0, 2.0, f64::NAN] {
            for a in [0.0, 1e-9, 0.2, 1.0, 5.0] {
                for layer in [0.0, 0.004, 0.5, 1.0] {
                    let v = fold_second(a, layer, Some(&rec(kind, fo)));
                    assert!(v.is_finite() && (0.0..=5.0).contains(&v), "{kind} {fo} {a} {layer}：{v}");
                    if fo > 0.002 && fo <= 1.0 && a <= fo {
                        assert!(v <= 1.0, "{kind} {fo} {a} {layer}：{v}");
                    }
                }
            }
        }
    }
}

/// 8 ビットの畳みの α（[`fold_alpha8`](crate::tree::fold_alpha8)）：描く命令の α と層の不透明度を、単精度で 255 倍して 0.5 を
/// 足して切り捨てた 8 ビットにし、積を 255 で丸めて割る（Chrome 158 の出力から測った値。ADR-210 (3)(c)）。数でない値・負は 0、
/// 1 を超える値は 255。
#[test]
fn fold_alpha8_matches_measured_values() {
    use crate::tree::fold_alpha8 as f;
    for (draw, layer, want) in [
        (1.0, 0.7, 179),
        (1.0, 0.5, 128),
        (1.0, 0.3, 77),
        (1.0, 0.6, 153),
        (1.0, 0.8, 204),
        (0.6, 0.8, 122),
        (0.7, 0.8, 143),
        (0.5, 0.5, 64),
        (115.0 / 255.0, 0.7, 81),
        (1.0, 1.0, 255),
        (0.0, 0.7, 0),
        (0.7, 0.0, 0),
        (1.0, 0.001, 0),
        (1.0, 0.002, 1),
    ] {
        assert_eq!(f(draw, layer), want, "{draw} {layer}");
        assert_eq!(f(layer, draw), want, "{layer} {draw}");
    }
    for bad in [f64::NAN, -1.0, f64::NEG_INFINITY, -0.0] {
        assert_eq!(f(bad, 0.7), 0, "{bad}");
        assert_eq!(f(0.7, bad), 0, "{bad}");
    }
    for big in [1.5, 1e300, f64::INFINITY] {
        assert_eq!(f(big, 0.7), 179, "{big}");
        assert_eq!(f(0.7, big), 179, "{big}");
        assert_eq!(f(big, big), 255, "{big}");
    }
}

/// 長い filter の並びでも、木を作る段の見積もり ≥ 実際（[`build_checked`] が確かめる。M4 の単位 E1d）：飛ばす filter だけの長い
/// 並び（畳む群・畳まない群）・飛ばす filter の間の生きた filter・CSS の関数と url の互い違い・要素を指す feImage のある型紙の
/// くり返し・多くの要素が同じ並びを使う。
#[test]
fn long_filter_lists_fit_the_build_estimate() {
    let region = "filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"9\"";
    let defs = format!(
        "<defs><rect id=\"t\" width=\"2\" height=\"2\"/></defs><filter id=\"a\" {region} height=\"9\"><feOffset/></filter>\
         <filter id=\"z\" {region} height=\"0\"><feOffset/></filter>\
         <filter id=\"i\" {region} height=\"9\"><feImage href=\"#t\"/><feImage href=\"#t\" x=\"3\"/></filter>"
    );
    let rep = |s: &str, n: usize| vec![s; n].join(" ");
    let rect = "<rect width=\"5\" height=\"5\"";
    for body in [
        format!("{rect} style=\"filter: {}\"/>", rep("url(#z)", 300)),
        format!("{rect} opacity=\".5\" style=\"filter: {}\"/>", rep("url(#z)", 300)),
        format!("{rect} stroke=\"#000\" style=\"filter: {}\"/>", rep("url(#z)", 300)),
        format!("{rect} style=\"filter: {} url(#a) {}\"/>", rep("url(#z)", 150), rep("url(#z)", 150)),
        format!("{rect} style=\"filter: {}\"/>", rep("url(#a) url(#z)", 150)),
        format!("{rect} style=\"filter: {}\"/>", rep("invert(.1) url(#z) blur(1px) url(#a)", 80)),
        format!("{rect} style=\"filter: {}\"/>", rep("url(#a)", 300)),
        format!("{rect} style=\"filter: {}\"/>", rep("url(#i) url(#z)", 60)),
        format!("{rect} style=\"filter: {}\"/>", rep("blur(1px) url(#z)", 150)),
        // 頭の CSS の関数と url の間の飛ばす filter・飛ばす filter を挟んで続く CSS の関数（1 つの層の区間になる）
        format!("{rect} style=\"filter: {}\"/>", rep("invert(.1) url(#z)", 300)),
        format!("{rect} style=\"filter: {} url(#a)\"/>", rep("invert(.1) url(#z)", 300)),
        format!("{rect} style=\"filter: {}\"/>", rep("blur(1px) url(#z) invert(.1) url(#z)", 150)),
        format!("{rect} style=\"filter: invert(.1) {} url(#a)\"/>", rep("url(#z)", 300)),
        format!("{rect} style=\"filter: {}\"/>", rep("invert(.1) url(#z) url(#z) url(#z)", 75)),
        format!("{rect} opacity=\".5\" style=\"filter: {} invert(.1)\"/>", rep("url(#z)", 300)),
        (0..60).map(|_| format!("{rect} style=\"filter: url(#z) url(#i) invert(1) url(#a)\"/>")).collect::<String>(),
        (0..200).map(|_| format!("{rect} style=\"filter: url(#z) url(#z)\"/>")).collect::<String>(),
    ] {
        build_checked(&svg(&format!("{defs}{body}")));
    }
}

/// 入れ子の svg・symbol の表示の領域の切り取りと filter の並び（M4 の単位 E1d。ADR-210 (3)(d)）：生きた url の filter か
/// blur()・drop-shadow() があれば切らず、色の関数と飛ばす url の filter（領域が空・外接矩形で解けない）だけなら切る。2 つ以上の
/// 並びの url の filter が生きているかは群を閉じるときに決まるので、切り取りは譲る形で開き、生きたものがあれば外す。
#[test]
fn viewport_clip_yields_to_live_url_filters() {
    let region = "filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"9\"";
    let defs = format!(
        "<filter id=\"a\" {region} height=\"9\"><feOffset/></filter><filter id=\"z\" {region} height=\"0\"><feOffset/></filter>\
         <filter id=\"o\"><feOffset/></filter><clipPath id=\"k\"><rect width=\"4\" height=\"4\"/></clipPath>"
    );
    // 切り取りの残った群の数（形の clip の効果を指す群）
    let clipped = |attrs: &str, inner: &str| -> usize {
        let t = build_checked(&svg(&format!(
            "{defs}<svg x=\"10\" y=\"6\" width=\"30\" height=\"20\" {attrs}>{inner}</svg>"
        )));
        let es = t.effects.as_slice();
        t.groups
            .as_slice()
            .iter()
            .filter(|g| es.get(g.clip as usize).is_some_and(|e| e.kind == crate::tree::TEMPLATE_SHAPE))
            .count()
    };
    let rect = "<rect x=\"-6\" y=\"-4\" width=\"50\" height=\"34\"/>";
    let line = "<line x1=\"12\" y1=\"-6\" x2=\"12\" y2=\"30\" stroke=\"#000\" stroke-width=\"8\"/>";
    for (list, inner, want) in [
        ("", rect, 1),
        ("saturate(1)", rect, 1),
        // 飛ばす filter だけ：切る
        ("url(#z) saturate(1)", rect, 1),
        ("url(#z) url(#z)", rect, 1),
        ("url(#nope) url(#z)", rect, 1),
        ("saturate(1) url(#z) saturate(1)", rect, 1),
        ("url(#o) saturate(1)", line, 1),
        ("url(#o) url(#o)", line, 1),
        // 生きた url の filter・blur()・drop-shadow()・ただ 1 つの url：切らない
        ("url(#a)", rect, 0),
        ("url(#z)", rect, 0),
        ("url(#a) saturate(1)", rect, 0),
        ("url(#z) url(#a)", rect, 0),
        ("url(#a) url(#z)", rect, 0),
        ("url(#o) saturate(1)", rect, 0),
        ("url(#o) url(#a)", line, 0),
        ("url(#z) blur(0px)", rect, 0),
        ("url(#z) drop-shadow(1px 1px)", rect, 0),
    ] {
        let attrs = if list.is_empty() { String::new() } else { format!("style=\"filter: {list}\"") };
        assert_eq!(clipped(&attrs, inner), want, "{list}");
    }
    // 自分の clip-path が引ければ切らない（C6）。引けなければ filter で決まる
    assert_eq!(clipped("clip-path=\"url(#k)\" style=\"filter: url(#z) saturate(1)\"", rect), 0);
    assert_eq!(clipped("clip-path=\"url(#nope)\" style=\"filter: url(#z) saturate(1)\"", rect), 1);
    assert_eq!(clipped("clip-path=\"url(#nope)\" style=\"filter: url(#z) url(#a)\"", rect), 0);
}

/// 入れ子の型紙の敵対的な形（ADR-211）：`n` は入れ子の深さ・並びの数・参照の数。
/// - `deep`：mask の中の群の中に次の mask（深さ `n`）。どの mask も 1 度ずつ参照する
/// - `deep-group`：同じ形で、群が不透明度の層（中の矩形は 2 つ：α に畳まれない）
/// - `deep-clip`：同じ形で、群に clip-path（据える clip の群）と多めの矩形
/// - `wide-defs`：mask の中の defs に `n` 個の mask（どれも参照する）。外の mask を `n` 度参照する
/// - `wide-clip`：同じ形で、中が clipPath
/// - `outer-groups`：`n` 段の不透明度の群のいちばん中に mask（群の始まりがみな mask の始まりと同じ）。mask を `n` 度参照する
/// - `empty-groups`：mask だけを持つ不透明度の群を `n` 個並べたあとに mask。その mask を `n` 度参照する
/// - `pattern`：pattern の中の defs に `n` 個の mask。pattern を `n` 度塗る
fn nested_templates(kind: &str, n: usize) -> String {
    let rect = |w: u32, extra: &str| format!("<rect width=\"{w}\" height=\"5\" {extra}/>");
    let mask_ref = |id: &str| rect(3, &format!("mask=\"url(#{id})\""));
    let each = |f: &dyn Fn(usize) -> String| -> String { (0..n).map(f).collect() };
    let deep = |open: &str, inner: &str| {
        let mut body = String::new();
        for k in 0..n {
            body = format!("{open}<mask id=\"t{k}\" width=\"1\" height=\"1\">{body}</mask>{inner}</g>");
        }
        format!("{body}{}", each(&|k| mask_ref(&format!("t{k}"))))
    };
    let body = match kind {
        "deep" => deep("<g>", &rect(5, "fill=\"#c63\"")),
        "deep-group" => deep("<g opacity=\".5\">", &format!("{}{}", rect(5, ""), rect(4, ""))),
        "deep-clip" => format!(
            "<clipPath id=\"c\"><rect width=\"9\" height=\"9\"/></clipPath>{}",
            deep("<g clip-path=\"url(#c)\">", &rect(5, "").repeat(4))
        ),
        "wide-defs" | "wide-clip" => {
            let (el, prop) = if kind == "wide-defs" { ("mask", "mask") } else { ("clipPath", "clip-path") };
            format!(
                "<mask id=\"T\"><defs>{}</defs>{}</mask>{}{}",
                each(&|k| format!("<{el} id=\"m{k}\">{}</{el}>", rect(5, ""))),
                rect(9, ""),
                each(&|k| rect(3, &format!("{prop}=\"url(#m{k})\""))),
                each(&|_| mask_ref("T"))
            )
        }
        "outer-groups" => format!(
            "{}<mask id=\"T\">{}</mask>{}{}{}",
            "<g opacity=\".5\">".repeat(n),
            rect(9, ""),
            rect(1, ""),
            format!("{}</g>", rect(2, "")).repeat(n),
            each(&|_| mask_ref("T"))
        ),
        "empty-groups" => format!(
            "{}<mask id=\"T\">{}</mask>{}{}",
            each(&|k| format!("<g opacity=\".5\"><mask id=\"e{k}\"/></g>")),
            rect(9, ""),
            each(&|k| mask_ref(&format!("e{k}"))),
            each(&|_| mask_ref("T"))
        ),
        _ => format!(
            "<pattern id=\"P\" width=\"9\" height=\"9\" patternUnits=\"userSpaceOnUse\"><defs>{}</defs>{}</pattern>{}{}",
            each(&|k| format!("<mask id=\"m{k}\">{}</mask>", rect(5, ""))),
            rect(4, ""),
            each(&|k| mask_ref(&format!("m{k}"))),
            each(&|_| rect(3, "fill=\"url(#P)\""))
        ),
    };
    svg(&body)
}

const NESTED_KINDS: [&str; 9] = [
    "deep",
    "deep-group",
    "deep-clip",
    "wide-defs",
    "wide-clip",
    "outer-groups",
    "empty-groups",
    "pattern",
    "deep-wide",
];

/// 見積もり ≥ 実際：型紙の範囲の間にほかの型紙の節と群が入る形（入れ子の型紙・描かない入れ物の中の型紙の並び・外の群）。
/// 平らにする段は、型紙の節の並びを参照ごとに、持ち主の同じ節と群だけを鎖でたどる（ADR-211）：範囲をなめると、間に入った
/// ものの数 × 参照の数の手間がかかり、見積もり（参照ごとに持ち主の同じ節と群を数える）を下回っていた（深さ 273 から。
/// defs の中の 202 個の mask を持つ mask を 202 度参照する形から）。手間が大きさに比例することも確かめる（2 乗に戻れば落ちる：
/// 比を見る大きさは、範囲をなめていたときの 2 乗の項が比例の項より大きくなる所に取る）。
#[test]
fn nested_templates_fit_the_estimate() {
    let work = |src: &str| {
        // 見積もり ≥ 実際（手間・確保）と、見積もりの上限で作れることは `build` が確かめる
        build(src).unwrap();
        let d = crate::doc::parse(src.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
        let mut w = Watch::default();
        d.build_watch(&crate::Resources::NONE, &Never, &mut w).unwrap();
        w.work
    };
    for kind in NESTED_KINDS {
        // 比を見る大きさ：外の群（深さの上限 1,024 の内）と中身が型紙だけの群は、2 乗の項の係数が小さいので大きく取る
        // （200 → 400 では範囲をなめていたときも 2.6 倍・2.5 倍）。深い入れ子の各段の並びは 16 の倍数
        let n = match kind {
            "outer-groups" => 500,
            "empty-groups" => 1000,
            "deep-wide" => 192,
            _ => 200,
        };
        let src = |n: usize| {
            if kind == "deep-wide" {
                // 深い入れ子のどの段にも、defs の中の mask の並び（深さ 16 × 並び n ÷ 16）
                let per = n / 16;
                let mut body = String::new();
                let mut refs = String::new();
                for k in 0..16 {
                    let side: String = (0..per)
                        .map(|j| format!("<mask id=\"s{k}-{j}\"><rect width=\"5\" height=\"5\"/></mask>"))
                        .collect();
                    body = format!(
                        "<g opacity=\".5\"><mask id=\"t{k}\"><defs>{side}</defs>{body}</mask><rect width=\"5\" height=\"5\"/><rect width=\"4\" height=\"5\"/></g>"
                    );
                    for j in 0..per {
                        refs.push_str(&format!("<rect width=\"3\" height=\"3\" mask=\"url(#s{k}-{j})\"/>"));
                        refs.push_str(&format!("<rect width=\"3\" height=\"3\" mask=\"url(#t{k})\"/>"));
                    }
                }
                svg(&format!("{body}{refs}"))
            } else {
                nested_templates(kind, n)
            }
        };
        let (a, b) = (work(&src(n)), work(&src(n * 2)));
        // 大きさが 2 倍なら手間もほぼ 2 倍（1.97〜2.03 倍。範囲をなめていたときは 3.0〜4.0 倍。pattern の中の並びだけは
        // 前から比例：pattern の中身は参照ごとにたどり直さない）
        assert!(b < a.saturating_mul(11) / 5, "{kind} {n}: {a} → {b}");
    }
    // 読む段の深さの上限に近い入れ子と、広い並び（直す前は見積もりの 1.7 倍・10 倍の手間）
    build(&nested_templates("deep", 500)).unwrap();
    build(&nested_templates("wide-defs", 1500)).unwrap();
}

/// 入れ子の型紙の形で、計画と描く段も見積もりの内で、範囲の描画が全体の切り出しと同じ（`fuzzing::render_ops` の確かめ）。
#[test]
fn nested_templates_pass_render_checks() {
    let mut reached = 0;
    for kind in NESTED_KINDS.iter().filter(|k| **k != "deep-wide") {
        for head in [[0u8, 0, 0, 0], [8, 128, 128, 0x33], [1, 40, 80, 0x77]] {
            let mut data = head.to_vec();
            data.extend_from_slice(nested_templates(kind, 40).as_bytes());
            let out = crate::fuzzing::render_ops(&data);
            assert_eq!(out.check, crate::fuzzing::Check::Ok, "{kind} {head:?}");
            reached += usize::from(out.reached);
        }
    }
    assert!(reached >= 8, "{reached}");
}

/// 描いた画素の全体（RGBA8 乗算済み）。
fn pixels(src: &str) -> Vec<u8> {
    use crate::pixmap::PixmapMut;
    use crate::plan::RenderOptions;
    let t = build(src).unwrap();
    let plan = t.plan(&RenderOptions::DEFAULT, &Never).unwrap();
    let (w, h) = (plan.pixel_size().width, plan.pixel_size().height);
    let mut px = vec![0u8; (w * h * 4) as usize];
    plan.render(&mut PixmapMut::new(&mut px, w, h, (w * 4) as usize).unwrap(), &Never).unwrap();
    px
}

/// 群の頭にほかの型紙が入る（群の始まりが、持ち主の違う節の位置）形は、型紙を群の外へ出した文書と同じ絵（平らにする段は
/// 群の始まりの位置で群を開く：節の鎖にその位置はない。ADR-211）。描く木・mask の中身・pattern の中身・feImage の参照先・
/// marker の中身・symbol・use の影の木で、不透明度の層・据える clip の群・filter の群・mask の群・中身が型紙だけの群・
/// 入れ子の群について。図形が 1 つだけの群（不透明度だけなら α に畳む：畳む節は、群の始まり以後の持ち主の同じ最初の節を
/// 鎖の表で引く。群の頭の型紙の節ではない）も。
#[test]
fn groups_starting_at_other_templates_draw_the_same() {
    let inner = "<mask id=\"m\" maskUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"60\" height=\"60\"><rect x=\"5\" y=\"5\" width=\"40\" height=\"30\" fill=\"#fff\"/><circle cx=\"30\" cy=\"30\" r=\"12\" fill=\"#888\"/></mask>";
    let clip = "<clipPath id=\"c\"><rect x=\"8\" y=\"8\" width=\"45\" height=\"45\"/></clipPath>";
    // 図形の組：(群の中の図形, 群のあとに置く図形)。2 つ目は図形が 1 つだけの群（型紙は群のあとの図形が参照する）
    let shape_sets = [
        (
            "<rect x=\"2\" y=\"2\" width=\"50\" height=\"40\" fill=\"#06c\"/><circle cx=\"40\" cy=\"40\" r=\"18\" fill=\"#c30\" mask=\"url(#m)\"/>",
            "",
        ),
        (
            "<rect x=\"2\" y=\"2\" width=\"50\" height=\"40\" fill=\"#06c\"/>",
            "<circle cx=\"40\" cy=\"45\" r=\"14\" fill=\"#c30\" mask=\"url(#m)\"/>",
        ),
    ];
    // 群の属性（頭に型紙を入れる群）
    let groups = [
        "opacity=\".5\"",
        "clip-path=\"url(#c)\"",
        "opacity=\".7\" clip-path=\"url(#c)\"",
        "filter=\"blur(1px)\"",
        "mask=\"url(#m)\"",
        "style=\"mix-blend-mode:multiply\"",
        "style=\"isolation:isolate\" opacity=\".9\"",
    ];
    // 群の形：`{T}` は型紙を置く所、`{S}` は図形
    let forms = [
        // 群の頭に型紙
        "<g {A}>{T}{S}</g>",
        // 入れ子の群の頭に型紙（2 つの群が同じ位置で始まる）
        "<g {A}><g opacity=\".8\">{T}{S}</g><rect x=\"50\" y=\"50\" width=\"20\" height=\"20\" fill=\"#090\"/></g>",
        // 中身が型紙だけの群のあとに図形
        "<g {A}>{T}</g>{S}",
        // 図形のあとに、型紙から始まる群
        "<rect width=\"30\" height=\"70\" fill=\"#fc0\"/><g {A}>{T}{S}</g>",
        // 型紙が間に入る
        "<g {A}><rect width=\"30\" height=\"70\" fill=\"#fc0\"/>{T}{S}</g>",
    ];
    // 文脈：`{X}` に群の形を置く。`{D}` は外へ出した型紙の置き場
    let contexts = [
        "{D}{X}",
        "{D}<mask id=\"o\" maskUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"100\" height=\"100\"><rect width=\"100\" height=\"100\" fill=\"#777\"/>{X}</mask><rect width=\"100\" height=\"100\" fill=\"#333\" mask=\"url(#o)\"/><rect x=\"10\" y=\"10\" width=\"80\" height=\"80\" fill=\"#a0a\" opacity=\".5\" mask=\"url(#o)\"/>",
        "{D}<pattern id=\"o\" width=\"80\" height=\"80\" patternUnits=\"userSpaceOnUse\">{X}</pattern><rect width=\"100\" height=\"100\" fill=\"url(#o)\"/><circle cx=\"50\" cy=\"50\" r=\"30\" fill=\"url(#o)\" opacity=\".6\"/>",
        "{D}<filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"100\" height=\"100\"><feImage href=\"#o\"/></filter><defs><g id=\"o\">{X}</g></defs><rect width=\"100\" height=\"100\" filter=\"url(#f)\"/>",
        "{D}<marker id=\"o\" markerWidth=\"80\" markerHeight=\"80\" markerUnits=\"userSpaceOnUse\" overflow=\"visible\">{X}</marker><path d=\"M10 10 L60 20 L20 60\" fill=\"none\" stroke=\"#000\" marker-start=\"url(#o)\" marker-mid=\"url(#o)\"/>",
        "{D}<symbol id=\"o\" viewBox=\"0 0 100 100\">{X}</symbol><use href=\"#o\" width=\"80\" height=\"80\"/><use href=\"#o\" x=\"20\" y=\"20\" width=\"60\" height=\"60\" opacity=\".5\"/>",
        "{D}<defs><g id=\"o\">{X}</g></defs><use href=\"#o\"/><use href=\"#o\" x=\"10\" y=\"15\" opacity=\".5\"/>",
    ];
    let mut differ = 0;
    for ctx in contexts {
        for form in forms {
            for attr in groups {
                for (shapes, after) in shape_sets {
                    let with = |nested: bool| {
                        let (t, d) = if nested { (inner, String::new()) } else { ("", inner.to_string()) };
                        let x = form.replace("{A}", attr).replace("{T}", t).replace("{S}", shapes);
                        svg(&ctx.replace("{D}", &format!("{clip}{d}")).replace("{X}", &format!("{x}{after}")))
                    };
                    let (a, b) = (pixels(&with(true)), pixels(&with(false)));
                    assert!(a == b, "{ctx} {form} {attr} {shapes}");
                    // 何か描いている（空の絵どうしを比べていない）
                    differ += usize::from(a.iter().any(|&v| v != 0));
                }
            }
        }
    }
    assert_eq!(differ, contexts.len() * forms.len() * groups.len() * shape_sets.len());
}

/// 描く木の表示の並びの、命令の種類の列。
fn main_op_kinds(src: &str) -> Vec<u8> {
    let t = build(src).unwrap();
    t.ops.as_slice()[..t.main_ops as usize].iter().map(|o| o.kind).collect()
}

/// 持ち主の同じ節を持たない層の群（中身が型紙だけの入れ子の svg の、表示の領域の切り取りの群）は、群の始まりの位置で開く：
/// 外の群を下ろす前（範囲をなめていた歩きと同じ並び。次の節の位置まで待つと、外の群を下ろしたあとになる：画素は同じでも
/// 表示の並びが変わる。ADR-211）。
#[test]
fn groups_without_own_nodes_open_at_their_start() {
    use crate::tree::{
        OP_CLIP_BEGIN as CB, OP_CLIP_PAINT as CP, OP_CLIP_POP as CO, OP_CLIP_SET as CS, OP_MASK_BEGIN as MB,
        OP_MASK_END as ME, OP_PAINT as PA, OP_POP as PO, OP_PUSH as PU,
    };
    let kinds = main_op_kinds(&svg(
        "<g opacity=\".5\"><rect width=\"40\" height=\"40\"/><rect width=\"30\" height=\"30\" fill=\"#c63\"/><svg width=\"20\" height=\"20\"><mask id=\"m\"><rect width=\"9\" height=\"9\" fill=\"#fff\"/></mask></svg></g><rect width=\"50\" height=\"50\" mask=\"url(#m)\"/>",
    ));
    // 不透明度の群（図形 2 つ・中身のない svg の切り取りの群）、mask つきの rect の層
    assert_eq!(kinds, [PU, PA, PA, CB, CP, CS, CO, PO, PU, PA, MB, PA, ME, PO]);
}

/// 描かない型紙（外接矩形の幅か高さが 0 の要素に掛けた objectBoundingBox の中身）の並びは、何も見ずに終わる：並びの終わりを
/// 型紙の始まりにする（並びは鎖の頭から始まり、鎖の頭は型紙の範囲の内。ADR-211）。節の写しも作らない。
#[test]
fn skipped_templates_emit_nothing() {
    use crate::tree::{OP_MASK_BEGIN as MB, OP_MASK_END as ME, OP_PAINT as PA, OP_POP as PO, OP_PUSH as PU};
    let src = svg(
        "<mask id=\"m\" maskContentUnits=\"objectBoundingBox\"><rect width=\"1\" height=\"1\" fill=\"#fff\"/><g opacity=\".5\"><rect width=\".5\" height=\".5\" fill=\"#fff\"/></g></mask><line x1=\"0\" y1=\"10\" x2=\"50\" y2=\"10\" stroke=\"#000\" stroke-width=\"4\" mask=\"url(#m)\"/><rect y=\"30\" width=\"50\" height=\"50\" mask=\"url(#m)\"/>",
    );
    // 高さ 0 の line の mask は中身なし、rect の mask は中身 2 つ（不透明度の群は α に畳む）
    assert_eq!(main_op_kinds(&src), [PU, PA, MB, ME, PO, PU, PA, MB, PA, PA, ME, PO]);
    // 節：mask の中身 2 つ・line・rect・rect の mask の写し 2 つ
    assert_eq!(build(&src).unwrap().nodes.len(), 6);
}

/// 層（不透明度・混ぜ方の群。自分も）のただ 1 つの中身の filter の要素だけに、要る範囲を切る印が付く（見える矩形の効果の
/// `single`）。ほかの中身・mask・型紙の中の filter には付かない（M4 の単位 E2c。ADR-214 (4)(c)）。
#[test]
fn only_the_sole_content_of_a_layer_is_marked() {
    let f = "<filter id=\"f\"><feFlood result=\"k\"/><feDisplacementMap in=\"SourceGraphic\" in2=\"k\" scale=\"9\"/></filter>\
             <filter id=\"g\" filterUnits=\"userSpaceOnUse\" width=\"9\" height=\"9\"><feFlood/></filter>";
    let one = "<rect width=\"9\" height=\"9\" filter=\"url(#f)\"/>";
    let rect = "<rect width=\"5\" height=\"5\" stroke=\"red\"/>";
    let mask = format!("<mask id=\"m\">{one}</mask>");
    // 見える矩形の効果（1 つめ）の印の並び
    let marks = |body: &str| {
        let t = build_checked(&svg(&format!("{f}{body}")));
        let seen = t.effects.as_slice().iter().filter(|e| e.own == crate::tree::EFFECT_VISIBLE).map(|e| e.single);
        let seen: Vec<u8> = seen.collect();
        assert!(seen.chunks(2).all(|p| p.len() == 2 && p[1] == 0), "{body}");
        seen.chunks(2).map(|p| p[0]).collect::<Vec<_>>()
    };
    for (body, want) in [
        (one.replace("/>", " opacity=\".5\"/>"), vec![1]),
        (one.replace("/>", " style=\"mix-blend-mode:screen\"/>"), vec![1]),
        (format!("<g opacity=\".5\"><g><g>{one}</g></g></g>"), vec![1]),
        (format!("<g opacity=\".5\"><g mask=\"url(#none)\">{one}</g></g>"), vec![1]),
        (format!("<g opacity=\".5\"><g filter=\"url(#f)\">{rect}{rect}</g></g>"), vec![1]),
        (one.to_string(), vec![0]),
        (format!("<g style=\"isolation:isolate\">{one}</g>"), vec![0]),
        (format!("<g opacity=\".5\">{rect}{one}</g>"), vec![0]),
        (format!("<g opacity=\".5\">{one}{rect}</g>"), vec![0]),
        (format!("<g opacity=\".5\">{one}{one}</g>"), vec![0, 0]),
        (format!("<g opacity=\".5\"><g filter=\"url(#g)\"/>{one}</g>"), vec![0]),
        (format!("<g opacity=\".5\">{one}<g filter=\"url(#g)\"/></g>"), vec![0]),
        (format!("<g>{one}</g><g opacity=\".5\">{rect}</g>"), vec![0]),
        (format!("{mask}<g opacity=\".5\" mask=\"url(#m)\">{rect}</g>"), vec![0]),
        (format!("{mask}<g opacity=\".5\"><g mask=\"url(#m)\">{rect}</g></g>"), vec![0]),
        (format!("{mask}<g opacity=\".5\"><g mask=\"url(#m)\">{one}</g></g>"), vec![0, 0]),
        // 層の中で filter のある型紙を閉じたら、どちらにも付けない（型紙の中の filter に付けないため）
        (format!("<g opacity=\".5\">{one}{mask}</g><rect width=\"5\" height=\"5\" mask=\"url(#m)\"/>"), vec![0, 0]),
        (
            format!(
                "<g opacity=\".5\">{one}<mask id=\"m\">{rect}</mask></g><rect width=\"5\" height=\"5\" mask=\"url(#m)\"/>"
            ),
            vec![1],
        ),
    ] {
        assert_eq!(marks(&body), want, "{body}");
    }
}

/// `vi`・`vb` は、図形の属性でも要素の書字の向きで読む（500 × 300 の文書）。
#[test]
fn inline_units_in_shape_attributes() {
    let x = |mode: &str, unit: &str| {
        let t = build(&format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"500\" height=\"300\"><line writing-mode=\"{mode}\" x1=\"10{unit}\" \
             x2=\"90\" y1=\"5\" y2=\"9\" stroke=\"red\"/></svg>"
        ))
        .unwrap();
        let n = t.nodes.as_slice()[0];
        n.bounds.x0
    };
    let (v, h) = ("vertical-rl", "horizontal-tb");
    assert_eq!((x(h, "vi"), x(h, "vb")), (x(h, "vw"), x(h, "vh")));
    assert_eq!((x(v, "vi"), x(v, "vb")), (x(h, "vh"), x(h, "vw")));
    assert!(x(h, "vw") != x(h, "vh"));
}

/// 変形の 2 つ目の長さの `vi`・`vb` と、縦書きの大きさの組：弱い宣言が後から来る形と、受け継いだ書字の向き。
#[test]
fn vertical_groups_and_second_lengths() {
    let y = |style: &str| {
        let body = format!("<rect writing-mode=\"vertical-rl\" width=\"5\" height=\"5\" style=\"{style}\"/>");
        let head = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"500\" height=\"300\">";
        build(&format!("{head}{body}</svg>")).unwrap().nodes.as_slice()[0].bounds.y0
    };
    for (unit, want) in [("vi", 30.0), ("vb", 50.0), ("vh", 30.0)] {
        assert_eq!(y(&format!("transform:translate(1px,10{unit})")), want, "{unit}");
        assert_eq!(y(&format!("translate:1px 10{unit}")), want, "{unit}");
    }
    let v = |sheet: &str, rect: &str| {
        rect_size(&format!(
            "<style>{sheet}</style><g style=\"writing-mode:vertical-lr\"><rect class=\"a\" {rect}/></g>"
        ))
    };
    assert_eq!(v("rect.a{width:3px;height:4px}rect{width:9px;height:8px}", ""), (3.0, 4.0));
    assert_eq!(v("rect.a{block-size:3px;inline-size:4px}rect{width:9px;height:8px}", ""), (3.0, 4.0));
    assert_eq!(v("rect.a{width:3px;height:4px}rect{block-size:9px;inline-size:8px}", ""), (3.0, 4.0));
    assert_eq!(v("", "style=\"writing-mode:inherit;block-size:3px;inline-size:4px\""), (3.0, 4.0));
    // 物理の名前の中でも `!important` が勝つ
    assert_eq!(v("", "style=\"width:3px!important;width:9px;block-size:7px;height:4px\""), (3.0, 4.0));
    // `use` の論理の大きさも、中の要素が受け継ぐ
    let used = |style: &str| {
        let r = "<defs><rect id=\"q\" width=\"5\" height=\"6\" style=\"width:inherit;height:inherit\"/></defs>";
        let g = format!(
            "{r}<g style=\"writing-mode:vertical-lr;width:8px;height:9px\"><use href=\"#q\" style=\"{style}\"/></g>"
        );
        let t = build(&svg(&g)).unwrap();
        let b = t.nodes.as_slice().iter().find(|n| n.owner == 0).map(|n| n.bounds);
        b.map(|b| (b.x1 - b.x0, b.y1 - b.y0))
    };
    assert_eq!((used("inline-size:3px;block-size:4px"), used("")), (Some((4.0, 3.0)), None));
    // 割合の混じった変形を受け継ぐ子・個別の変形のあと・奥行きの基準点
    let x = |style: &str| {
        let body = format!(
            "<g writing-mode=\"vertical-rl\" style=\"{style}\"><rect id=\"r\" width=\"5\" height=\"5\" style=\"transform:inherit\"/></g>"
        );
        let head = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"500\" height=\"300\">";
        let b = build(&format!("{head}{body}</svg>")).unwrap().nodes.as_slice()[0].bounds;
        [b.x0, b.y0, b.x1, b.y1]
    };
    for style in [
        "transform:translate(10{},10%)",
        "translate:1px;transform:translate(10{})",
        "transform:rotateY(45deg);transform-origin:0 0 10{}",
    ] {
        let at = |unit: &str| x(&style.replace("{}", unit));
        assert_eq!((at("vi"), at("vb")), (at("vh"), at("vw")), "{style}");
        assert!(at("vh") != at("vw"), "{style}");
    }
}

/// 型紙の印の符号は、並びを変えない（印を持つ木の値が版の中で変わらないように、足すのは末だけ）。
#[test]
fn later_codes_keep_their_order() {
    use crate::error::Later::*;
    let order = [
        Gradient,
        Pattern,
        Opacity,
        Clip,
        Mask,
        Blend,
        Marker,
        Viewport,
        Filter,
        TransformBox,
        CssTransform,
        BackgroundImage,
        Supports,
        DisplayContents,
        WritingMode,
        Text,
        TextPath,
        TextDecoration,
        Baseline,
        VerticalText,
        Direction,
        RegisteredProperty,
    ];
    for (i, l) in order.into_iter().enumerate() {
        assert_eq!(crate::tree::code_later(i as u8 + 1), Some(l));
        assert_eq!(crate::tree::later_code(l), Some(i as u8 + 1));
    }
    assert_eq!(crate::tree::code_later(order.len() as u8 + 1), None);
}

/// 縦書きの要素が書いた `vi`・`vb` は、破線・CSS の形・グラデーション・pattern でも縦の向きで解く。受け継いだ値は書いた要素の
/// 向き、href の先の値は使う側（鎖の頭）の要素の向き（84 の組を Chrome 159 の絵と照らした）。
#[test]
fn vertical_lengths_in_strokes_shapes_and_paints() {
    let grad = |attrs: &str| {
        format!(
            "<linearGradient id=\"g\" {attrs} x1=\"2@\" x2=\"9@\" gradientUnits=\"userSpaceOnUse\">\
             <stop stop-color=\"red\"/><stop offset=\"1\" stop-color=\"blue\"/></linearGradient>"
        )
    };
    let pat = |attrs: &str| {
        format!(
            "<pattern id=\"g\" {attrs} x=\"2@\" width=\"8@\" height=\"7@\" patternUnits=\"userSpaceOnUse\">\
             <rect width=\"5\" height=\"5\"/></pattern>"
        )
    };
    let (v, h) = ("writing-mode=\"vertical-rl\"", "writing-mode=\"horizontal-tb\"");
    let filled = "<rect width=\"90\" height=\"60\" fill=\"url(#g)\"/>";
    let line = "d=\"M0 30H90\" stroke=\"red\" stroke-width=\"9\"";
    let clip = |shape: &str| format!("<rect {v} width=\"90\" height=\"60\" style=\"clip-path:{shape}\"/>");
    for body in [
        format!("<path {v} {line} stroke-dasharray=\"10@ 5@\"/>"),
        format!("<path {v} {line} stroke-dasharray=\"10@\" stroke-dashoffset=\"7@\"/>"),
        format!("<g {v} stroke-dasharray=\"10@ 5@\"><path {h} {line}/></g>"),
        format!("<g {v} stroke-dasharray=\"10@ 5@\"><path {h} {line} stroke-dasharray=\"inherit\"/></g>"),
        clip("inset(1px 10@ 0 0)"),
        clip("inset(0 round 9@)"),
        clip("circle(9@ at 10@ 30px)"),
        clip("ellipse(9@ 8@)"),
        clip("polygon(0 0,20@ 0,5@ 50px)"),
        format!(
            "<g {v} style=\"clip-path:inset(1px 10@ 0 0)\"><rect {h} width=\"90\" height=\"60\" style=\"clip-path:inherit\"/></g>"
        ),
        grad(v) + filled,
        grad(v).replace("\"g\"", "\"a\"") + &format!("<linearGradient id=\"g\" {v} href=\"#a\"/>") + filled,
        pat(v) + filled,
        pat(v).replace("\"g\"", "\"a\"") + &format!("<pattern id=\"g\" {v} href=\"#a\"/>") + filled,
    ] {
        let draw = |unit: &str| {
            let head = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"90\" height=\"60\">";
            pixels(&format!("{head}{}</svg>", body.replace('@', unit)))
        };
        let (vh, vw) = (draw("vh"), draw("vw"));
        assert!(vh != vw, "{body}");
        assert!(draw("vi") == vh && draw("vb") == vw, "{body}");
    }
    // 横書きの鎖の頭は、縦書きの先から受け継いだ長さも横で解く
    let head = grad(v).replace("\"g\"", "\"a\"") + &format!("<linearGradient id=\"g\" {h} href=\"#a\"/>") + filled;
    let draw = |unit: &str| {
        pixels(&format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"90\" height=\"60\">{}</svg>",
            head.replace('@', unit)
        ))
    };
    assert!(draw("vi") == draw("vw") && draw("vi") != draw("vh"));
}

/// `use` の写しの中では `@layer` の順を見ず、詳細度と書いた順だけで決まる（Chrome 159 と同じ。`!important` も。元の要素は層の順）。
#[test]
fn layers_do_not_order_rules_in_use_copies() {
    for (css, want) in [
        (".p{width:30px} @layer a{rect.p{width:10px}}", [30.0, 10.0, 10.0]),
        ("@layer a{.p{width:10px!important}} .p{width:30px!important}", [10.0, 30.0, 30.0]),
        ("@layer lo,hi; @layer hi{.p{width:30px}} @layer lo{.p{width:12px}}", [30.0, 12.0, 12.0]),
        ("@layer a{.p{width:12px}} .p{width:30px}", [30.0; 3]),
        (".p{width:30px} @layer a{.p{width:12px}}", [30.0, 12.0, 12.0]),
        ("@layer a{@layer b{.p{width:12px}} .p{width:30px}} @layer a{@layer b{.p{width:44px}}}", [30.0, 44.0, 44.0]),
        ("@layer hi{.p{width:30px!important}} @layer lo{.p{width:12px!important}}", [30.0, 12.0, 12.0]),
    ] {
        let rect = |id: &str| format!("<rect {id}class=\"p\" height=\"8\"/>");
        let t = build(&svg(&format!(
            "<style>{css}</style>{}<defs>{}<g id=\"k\"><use href=\"#q\"/></g></defs><use href=\"#q\"/><use href=\"#k\"/>",
            rect(""),
            rect("id=\"q\" ")
        )))
        .unwrap();
        let got: Vec<f64> = t.nodes.as_slice().iter().map(|n| n.bounds.x1 - n.bounds.x0).collect();
        assert_eq!(got, want, "{css}");
    }
}

/// 層の順だけが違うときは、入れ子の参照先も外側の根 1 つで照らす。強さの違う層がなければ照らし直さず、当たり方の変わる規則が
/// あれば参照先ごとに照らす。
#[test]
fn layered_copies_share_the_outer_root() {
    let body = "<g id=\"o\"><clipPath><g id=\"m\"><rect id=\"r\" class=\"p\" height=\"8\"/></g></clipPath></g>\
                <rect id=\"s\" class=\"p\" height=\"8\"/><use href=\"#o\"/><use href=\"#m\"/><use href=\"#r\"/><use href=\"#s\"/>";
    let (two, nested) = (".p{width:30px} @layer a{.p{width:12px}}", "g>rect{height:9px}");
    for (css, roots, want) in [
        (two.to_owned(), 2, vec![30.0, 12.0, 12.0, 12.0]),
        ("@layer a{.p{width:12px}} @layer a{.p{width:14px}}".to_owned(), 0, vec![14.0; 4]),
        ("@layer a,b; .p{width:12px}".to_owned(), 0, vec![12.0; 4]),
        (format!("{two}{nested}"), 4, vec![30.0, 12.0, 12.0, 12.0]),
    ] {
        let text = svg(&format!("<style>{css}</style>{body}"));
        let d = crate::doc::parse(text.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
        assert_eq!(d.styles().shadow.roots.len(), roots, "{css}");
        let got: Vec<f64> = build(&text).unwrap().nodes.as_slice().iter().map(|n| n.bounds.x1 - n.bounds.x0).collect();
        assert_eq!(got, want, "{css}");
    }
}

/// clipPath の中に書いた図形を `use`・feImage で描くとき、pattern の塗りと線が消えない。clipPath の中の pattern・mask・marker の中身も
/// 描く（Chrome 159 と 15 の形で照らした）。文脈の規則のない・層だけ・当たり方の変わる文書のどれでも同じ。
#[test]
fn paints_inside_clip_paths_survive_references() {
    let q = "<pattern id=\"q\" width=\"4\" height=\"4\" patternUnits=\"userSpaceOnUse\"><rect width=\"2\" height=\"4\" fill=\"red\"/></pattern>\
             <filter id=\"f\" x=\"0\" y=\"0\" width=\"1\" height=\"1\"><feImage href=\"#r\"/></filter>";
    let rect = |attrs: &str| format!("<rect {attrs} width=\"30\" height=\"30\" fill=\"url(#q)\"/>");
    let draw = |css: &str, wrap: &str, body: &str| {
        let body = body.replace('{', &format!("<{wrap}>")).replace('}', &format!("</{wrap}>"));
        pixels(&format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"40\" height=\"40\"><style>{css}</style>{q}{body}</svg>"
        ))
    };
    let used = "<use href=\"#r\"/>";
    let forms = [
        format!("{{{}}}{used}", rect("id=\"r\"")),
        format!("{{<g id=\"r\">{}</g>}}{used}", rect("")),
        format!(
            "{{<g fill=\"url(#q)\"><path id=\"r\" d=\"M5 5H30V30\" stroke-width=\"6\" stroke=\"url(#q)\"/></g>}}{used}"
        ),
        format!("{{<symbol id=\"r\">{}</symbol>}}{used}", rect("")),
        format!("{{<path id=\"r\" d=\"M5 5H30V30\" stroke-width=\"9\" stroke=\"url(#q)\"/>}}{used}"),
        format!("{{{}}}<rect width=\"40\" height=\"40\" filter=\"url(#f)\"/>", rect("id=\"r\"")),
        format!(
            "{{<pattern id=\"p\" width=\"20\" height=\"20\" patternUnits=\"userSpaceOnUse\">{}</pattern>}}<rect width=\"40\" height=\"40\" fill=\"url(#p)\"/>",
            rect("")
        ),
        format!("{{<mask id=\"m\">{}</mask>}}<rect width=\"40\" height=\"40\" mask=\"url(#m)\"/>", rect("")),
        format!(
            "{{<marker id=\"k\" markerWidth=\"20\" markerHeight=\"20\" markerUnits=\"userSpaceOnUse\">{}</marker>}}<path d=\"M5 5H20\" stroke=\"lime\" marker-start=\"url(#k)\"/>",
            rect("")
        ),
    ];
    for form in &forms {
        let want = draw("", "defs", form);
        assert!(want.iter().any(|&x| x != 0), "{form}");
        for css in ["", "@layer a{.p{x:1px}}", ".p{x:1px} @layer a{.p{x:2px}}", "a>b{x:1px}"] {
            assert!(draw(css, "clipPath", form) == want, "{css} {form}");
        }
    }
    // 文脈が重なっても、同じ辺は 1 つ
    for css in ["", "a>b{x:1px}"] {
        let src = svg(&format!("<style>{css}</style>{q}<clipPath>{}</clipPath>{used}", rect("id=\"r\"")));
        let d = crate::doc::parse(src.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
        let r =
            (0..d.xml.nodes.len() as u32).find(|&i| d.refs.of(i).iter().any(|e| e.kind == crate::doc::refs::EDGE_FILL));
        assert_eq!(d.refs.of(r.unwrap()).len(), 1, "{css}");
    }
    // 絵として描かない中身の塗りの辺は張らない（pattern の中身をこの clipPath で切っても、輪にならない）
    let pattern = "<pattern id=\"p\" width=\"8\" height=\"8\" patternUnits=\"userSpaceOnUse\"><rect width=\"4\" height=\"8\" clip-path=\"url(#c)\"/></pattern>";
    let clip =
        |fill: &str| format!("<g id=\"o\"><clipPath id=\"c\"><rect width=\"30\" height=\"30\"{fill}/></clipPath></g>");
    for used in ["", "<use href=\"#o\"/>"] {
        for first in [true, false] {
            let doc = |fill: &str| {
                let (a, b) = if first { (clip(fill), pattern.to_string()) } else { (pattern.to_string(), clip(fill)) };
                svg(&format!("{a}{b}<rect width=\"40\" height=\"40\" fill=\"url(#p)\"/>{used}"))
            };
            let src = doc(" fill=\"url(#p)\"");
            assert!(pixels(&src) == pixels(&doc("")), "{used} {first}");
            let d = crate::doc::parse(src.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
            assert!(
                (0..d.xml.nodes.len() as u32).all(|i| d.refs.of(i).iter().all(|e| e.removed == 0)),
                "{used} {first}"
            );
        }
    }
    // 自分を使う pattern は、使う形が clipPath の中にあっても断る
    let own = "<pattern id=\"p\" width=\"8\" height=\"8\"><use href=\"#r\"/></pattern><clipPath><rect id=\"r\" width=\"7\" height=\"8\" fill=\"url(#p)\"/></clipPath><rect width=\"40\" height=\"40\" fill=\"url(#p)\"/>";
    for css in ["", "@layer a{.p{x:1px}}", ".p{x:1px} @layer a{.p{x:2px}}", "a>b{x:1px}"] {
        assert_eq!(not_yet(&format!("<style>{css}</style>{own}")), Later::Pattern, "{css}");
    }
}

/// 写しで消える要素（clipPath・mask の中身など）は、層の順を見ない値で照らさない：その値からありもしない輪を作らず、分からない条件の
/// 規則でも断らない。
#[test]
fn layered_copies_skip_removed_elements() {
    let body = "<g id=\"o\"><clipPath id=\"c\"><rect class=\"p\" width=\"20\" height=\"30\"/></clipPath>\
                <rect x=\"22\" width=\"9\" height=\"9\" fill=\"red\"/></g>\
                <mask id=\"x\"><rect width=\"40\" height=\"40\" fill=\"white\" clip-path=\"url(#c)\"/></mask>\
                <rect width=\"40\" height=\"40\" fill=\"blue\" mask=\"url(#x)\"/><use href=\"#o\" y=\"25\"/>";
    let draw = |css: &str| pixels(&svg(&format!("<style>{css}</style>{body}")));
    assert!(draw(".p{mask:none} @layer a{.p{mask:url(#x)}}") == draw(""));
    let unsure = "@supports (offset-path: ray(45deg)) { @media all { .p{fill:red} } }";
    let hidden = format!("<style>.q{{x:1px}} @layer a{{.q{{x:2px}}}} .p{{fill:blue!important}} {unsure}</style>{body}");
    assert!(build(&svg(&hidden)).is_ok());
}

/// clipPath の中の図形を、切り抜きの形にも絵にも使うとき、形のほうの塗りは使わない：塗りの pattern の中身をその clipPath で切っても
/// 輪にならない（Chrome 159 と同じ）。形だけの clipPath を別に書いた文書と同じ絵になり、辺も取り除かない。
#[test]
fn clip_shapes_drawn_elsewhere_make_no_cycle() {
    let pat = |inner: &str| {
        format!("<pattern id=\"p\" width=\"8\" height=\"8\" patternUnits=\"userSpaceOnUse\">{inner}</pattern>")
    };
    let p = pat("<rect width=\"8\" height=\"8\" fill=\"blue\" clip-path=\"url(#c)\"/>");
    let grouped = pat("<g clip-path=\"url(#c)\"><rect width=\"8\" height=\"8\" fill=\"blue\"/></g>");
    let r = "<rect id=\"r\" width=\"4\" height=\"40\" fill=\"url(#p)\"/>";
    let line = "<path id=\"r\" d=\"M0 0H4V40H0Z\" stroke=\"url(#p)\" stroke-width=\"3\"/>";
    let all = "<rect width=\"40\" height=\"40\" fill=\"url(#p)\"/>";
    let inherited = "<g fill=\"url(#p)\"><clipPath id=\"c\"><rect id=\"r\" width=\"4\" height=\"40\"/></clipPath><rect width=\"40\" height=\"30\"/></g>";
    let forms = [
        format!("{p}<clipPath id=\"c\">{r}</clipPath><use href=\"#r\" x=\"20\"/>{all}"),
        format!("<clipPath id=\"c\">{r}</clipPath>{p}<use href=\"#r\" x=\"20\"/>{all}"),
        format!("{p}<clipPath id=\"c\">{line}</clipPath><use href=\"#r\" x=\"20\"/>{all}"),
        format!("{p}<clipPath id=\"c\">{r}</clipPath><defs><use href=\"#r\"/></defs>{all}"),
        format!("{p}<clipPath id=\"c\">{r}</clipPath><use href=\"#r\" display=\"none\"/>{all}"),
        format!("{p}<clipPath id=\"c\"><use href=\"#r\"/>{r}</clipPath>{all}"),
        format!("{p}<clipPath id=\"c\"><use href=\"#r\"/></clipPath><clipPath>{r}</clipPath>{all}"),
        format!(
            "{p}<clipPath id=\"c\"><rect width=\"4\" height=\"40\"/><marker><rect width=\"9\" height=\"9\" fill=\"url(#p)\"/></marker></clipPath>{all}"
        ),
        format!("{inherited}<defs>{grouped}</defs><use href=\"#r\" x=\"30\" fill=\"red\"/>"),
    ];
    let shape = "<clipPath id=\"s\"><rect width=\"4\" height=\"40\"/></clipPath>";
    for form in &forms {
        for css in ["", ".p{x:1px} @layer a{.p{x:2px}}", "a>b{x:1px}"] {
            let src = svg(&format!("<style>{css}</style>{shape}{form}"));
            let want = pixels(&src.replace("url(#c)", "url(#s)"));
            assert!(want.iter().any(|&x| x != 0), "{form}");
            assert!(pixels(&src) == want, "{css} {form}");
            let d = crate::doc::parse(src.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
            assert!((0..d.xml.nodes.len() as u32).all(|i| d.refs.of(i).iter().all(|e| e.removed == 0)), "{css} {form}");
        }
    }
    // 写しの中だけで当たる塗りも同じ
    let css = "<style>.q{fill:red} @layer a{.q.q{fill:url(#p)}}</style>";
    let src = svg(&format!(
        "{css}{shape}{p}<clipPath id=\"c\"><rect id=\"r\" class=\"q\" width=\"4\" height=\"40\"/></clipPath><use href=\"#r\" x=\"20\"/>{all}"
    ));
    assert!(pixels(&src) == pixels(&src.replace("url(#c)", "url(#s)")));
    // 形の塗りの pattern には型紙を作らず（見積もりに入れない）、形を切る clipPath には作る
    let q = "<pattern id=\"q\" width=\"9\" height=\"9\" patternUnits=\"userSpaceOnUse\"><rect width=\"5\" height=\"9\"/></pattern><clipPath><rect id=\"z\" width=\"9\" height=\"9\" fill=\"url(#q)\"/></clipPath><use href=\"#z\"/>";
    let many = "<rect width=\"2\" height=\"8\"/>".repeat(200);
    let doc = |fill: &str, clip: &str| {
        svg(&format!(
            "{q}{shape}{}<clipPath id=\"c\"><rect width=\"9\" height=\"40\" {fill} {clip}/></clipPath><rect width=\"40\" height=\"40\" fill=\"red\" clip-path=\"url(#c)\"/>",
            pat(&many)
        ))
    };
    let work = |src: &str| {
        let d = crate::doc::parse(src.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
        d.estimate_build(&crate::Resources::NONE, &Never).unwrap().work
    };
    let (plain, filled) = (work(&doc("fill=\"red\"", "")), work(&doc("fill=\"url(#p)\"", "")));
    assert!(filled < plain + 20_000, "{plain} → {filled}");
    let cut = doc("fill=\"url(#p)\"", "clip-path=\"url(#s)\"");
    assert!(pixels(&cut) != pixels(&doc("", "")));
    assert!(pixels(&cut) == pixels(&doc("", "clip-path=\"url(#s)\"")));
}

/// 切り抜きの形に書いた mask・filter も参照の輪に数える（切り抜きには効かないが、Chrome は輪とみることがある）：輪なら切って
/// 警告し、違う絵を黙って描かない。関係のない所に clipPath の中の塗りがあっても、形の mask は消えない。
#[test]
fn clip_shape_masks_and_filters_count_as_cycles() {
    let mask =
        |inner: &str| format!("<mask id=\"m\" maskUnits=\"userSpaceOnUse\" width=\"40\" height=\"40\">{inner}</mask>");
    let r = "<clipPath><rect id=\"r\" x=\"4\" y=\"4\" width=\"30\" height=\"30\" fill=\"url(#p)\"/></clipPath>";
    let p = |size: u32, fill: &str| {
        format!(
            "<pattern id=\"p\" width=\"{size}\" height=\"{size}\" patternUnits=\"userSpaceOnUse\"><rect width=\"{size}\" height=\"{size}\" fill=\"{fill}\" clip-path=\"url(#c)\"/></pattern>"
        )
    };
    let c = |effect: &str| format!("<clipPath id=\"c\"><rect width=\"4\" height=\"40\" {effect}/></clipPath>");
    let by_mask = mask("<use href=\"#r\"/>");
    let by_filter = "<filter id=\"m\"><feImage href=\"#r\"/></filter>";
    for src in [
        format!(
            "{r}{}{by_mask}{}<rect width=\"40\" height=\"40\" mask=\"url(#m)\"/>",
            p(8, "white"),
            c("mask=\"url(#m)\"")
        ),
        format!("{by_mask}{}{r}{}<use href=\"#r\"/>", c("mask=\"url(#m)\""), p(40, "lime")),
        format!("{by_filter}{}{r}{}<use href=\"#r\"/>", c("filter=\"url(#m)\""), p(40, "lime")),
    ] {
        let text = svg(&src);
        let d = crate::doc::parse(text.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
        let cycles = d.report().warnings().filter(|w| w.kind == crate::report::WarningKind::ReferenceCycle).count();
        assert!(cycles > 0, "{src}");
    }
    // 1 つ目は何も描かず、2 つ目は切り抜かずに塗る（Chrome と同じ）
    let first = svg(&format!(
        "{r}{}{by_mask}{}<rect width=\"40\" height=\"40\" mask=\"url(#m)\"/>",
        p(8, "white"),
        c("mask=\"url(#m)\"")
    ));
    assert!(pixels(&first).iter().all(|&x| x == 0));
    let second = svg(&format!("{by_mask}{}{r}{}<use href=\"#r\"/>", c("mask=\"url(#m)\""), p(40, "lime")));
    assert!(pixels(&second) == pixels(&second.replace(" clip-path=\"url(#c)\"", "")));
    let other = "<clipPath><rect id=\"z\" width=\"4\" height=\"4\" fill=\"url(#q)\"/></clipPath><use href=\"#z\"/><pattern id=\"q\" width=\"8\" height=\"8\"/>";
    let marked = format!(
        "<clipPath id=\"c\"><path id=\"r\" mask=\"url(#m)\" marker-end=\"url(#a)\" d=\"M4 8h28v16h-28z\"/></clipPath>\
         <marker id=\"a\" markerUnits=\"userSpaceOnUse\" markerWidth=\"12\" markerHeight=\"12\" overflow=\"visible\"><use href=\"#r\"/></marker>{}\
         <path fill=\"blue\" clip-path=\"url(#c)\" marker-end=\"url(#a)\" d=\"M12 8h24v16h-24z\"/>",
        mask("<rect width=\"10\" height=\"40\" fill=\"white\"/>")
    );
    let alone = pixels(&svg(&marked));
    assert!(alone.iter().any(|&x| x != 0) && alone == pixels(&svg(&format!("{other}{marked}"))));
}

/// 切り抜きの形だけに書いた mask・filter の中身も見積もりに数える（mask の型紙は、形だけに使っても作る）：中身が多くても、
/// 見積もりの内で木を作れる。clipPath の中の塗りがある文書（節を絵と形に分けて数える）とない文書で見る。
#[test]
fn effects_of_clip_shapes_are_counted() {
    let many = "<rect width=\"9\" height=\"9\" fill=\"white\"/>".repeat(400);
    let split = "<clipPath><rect id=\"z\" width=\"4\" height=\"4\" fill=\"url(#q)\"/></clipPath><use href=\"#z\"/><pattern id=\"q\" width=\"8\" height=\"8\"/>";
    for other in ["", split] {
        for (attr, def) in [
            ("mask", format!("<mask id=\"m\">{many}</mask>")),
            ("filter", format!("<filter id=\"m\"><feImage href=\"#g\"/></filter><defs><g id=\"g\">{many}</g></defs>")),
        ] {
            let doc = |effect: &str| {
                svg(&format!(
                    "{other}{def}<clipPath id=\"c\"><rect width=\"20\" height=\"20\" {effect}/></clipPath><rect width=\"40\" height=\"40\" clip-path=\"url(#c)\"/>"
                ))
            };
            let with = doc(&format!("{attr}=\"url(#m)\""));
            build(&with).unwrap();
            assert!(pixels(&with) == pixels(&doc("")), "{attr}");
        }
    }
}

/// 写しに現れない要素（mask の中身など）の値は、写しの中では「書いていない」のでなく「ない」：外側から受け継ぐ塗りの辺を張らず、
/// 描かない画像の印も失わない。
#[test]
fn elements_absent_from_copies_have_no_values() {
    let p = "<pattern id=\"p\" width=\"8\" height=\"8\" patternUnits=\"userSpaceOnUse\"><rect width=\"8\" height=\"8\" fill=\"blue\" mask=\"url(#m)\"/></pattern>\
             <g id=\"o\" fill=\"url(#p)\"><mask id=\"m\"><rect width=\"5\" height=\"40\" fill=\"white\"/></mask><rect width=\"30\" height=\"30\"/></g><use href=\"#o\" y=\"5\"/>";
    let image = "<g id=\"o\"><mask id=\"m\"><image style=\"display:none\" href=\"x.svg\" width=\"9\" height=\"9\"/><rect width=\"20\" height=\"40\" fill=\"white\"/></mask>\
                 <rect width=\"30\" height=\"30\"/></g><rect y=\"20\" width=\"40\" height=\"20\" fill=\"red\" mask=\"url(#m)\"/><use href=\"#o\"/>";
    // 消える要素が写しの末にあっても同じ
    let last = p.replace(
        "<mask id=\"m\"><rect width=\"5\" height=\"40\" fill=\"white\"/></mask><rect width=\"30\" height=\"30\"/></g>",
        "<rect width=\"30\" height=\"30\"/><mask id=\"m\"><rect width=\"5\" height=\"40\" fill=\"white\"/></mask></g>",
    );
    assert!(last != p);
    for body in [p, last.as_str(), image] {
        let draw = |css: &str| pixels(&svg(&format!("<style>{css}</style>{body}")));
        let want = draw("");
        assert!(want.iter().any(|&x| x != 0));
        for css in [".z{x:1px} @layer a{.z{x:2px}}", "a>b{x:1px}"] {
            assert!(draw(css) == want, "{css} {body}");
        }
    }
}

/// 写しの中だけで当たる塗りも、clipPath の中を絵として描くときに残る。層の写しは、同じ参照先を 2 度指しても続きの参照先を飛ばさない。
#[test]
fn layered_copies_keep_their_own_paints() {
    let p = "<pattern id=\"p\" width=\"4\" height=\"4\" patternUnits=\"userSpaceOnUse\"><rect width=\"2\" height=\"4\" fill=\"red\"/></pattern>";
    // 写しは層の順を見ないので、強さの大きい層の中の規則が勝つ
    let css = "<style>.q{fill:lime} @layer a{.q.q{fill:url(#p)}}</style>";
    let clip = "<g id=\"o\"><clipPath><rect id=\"r\" class=\"q\" width=\"30\" height=\"30\"/></clipPath></g><use href=\"#o\"/><use href=\"#r\"/>";
    let plain = format!("{p}<rect width=\"30\" height=\"30\" fill=\"url(#p)\"/>");
    assert!(pixels(&svg(&format!("{css}{p}{clip}"))) == pixels(&svg(&plain)));
    let two = "<defs><rect id=\"a\" class=\"q\" width=\"9\" height=\"9\"/><rect id=\"b\" class=\"q\" y=\"10\" width=\"30\" height=\"20\"/></defs>\
               <use href=\"#a\"/><use href=\"#a\"/><use href=\"#a\"/><use href=\"#b\"/>";
    let plain = format!(
        "{p}<rect width=\"9\" height=\"9\" fill=\"url(#p)\"/><rect y=\"10\" width=\"30\" height=\"20\" fill=\"url(#p)\"/>"
    );
    assert!(pixels(&svg(&format!("{css}{p}{two}"))) == pixels(&svg(&plain)));
}

/// 層のある文書の、入れ子の参照先（それぞれを `use` が指す）と多くの `use`：読む段の手間は文書の大きさに比例し、木を作る段の実際は
/// 見積もりの内。
#[test]
fn layered_copies_cost_grows_with_the_document() {
    let make = |deep: usize, wide: usize| {
        let open: String = (0..deep).map(|i| format!("<g id=\"g{i}\">")).collect();
        let uses: String = (0..deep).map(|i| format!("<use href=\"#g{i}\"/>")).collect();
        svg(&format!(
            "<style>.p{{width:9px}} @layer a{{.p{{width:4px}}}}</style><defs>{open}{}{}{uses}</defs>\
             <use href=\"#g0\"/><use href=\"#g{}\"/>",
            "<rect class=\"p\" height=\"2\"/>".repeat(wide),
            "</g>".repeat(deep),
            deep - 1
        ))
    };
    let parse = |text: &str| {
        let e = crate::estimate_parse(text.as_bytes(), &crate::ParseOptions::DEFAULT, &Never).unwrap();
        (e.work, e.peak_bytes)
    };
    let (a, b) = (parse(&make(100, 400)), parse(&make(200, 800)));
    assert!(b.0 < a.0 * 5 / 2 && b.1 < a.1 * 5 / 2, "{a:?} {b:?}");
    for (deep, wide) in [(1, 300), (60, 5), (200, 100)] {
        assert_eq!(build(&make(deep, wide)).unwrap().nodes.len(), wide * 2, "{deep} {wide}");
    }
}

/// 分からない条件の規則で決まった、入れ子の svg・use・symbol の大きさは、`inherit` で受ける要素があるときだけ断る。
#[test]
fn unsure_sizes_of_nested_viewports_need_a_reader() {
    let text = |css: &str, body: &str| format!("<style>@supports (offset-path: ray(45deg)) {{ {css} }}</style>{body}");
    let kid = |style: &str| format!("<rect width=\"7\" height=\"9\" style=\"{style}\"/>");
    let bodies = |style: &str| {
        let k = kid(style);
        [
            format!("<svg class=\"n\" width=\"60\" height=\"50\">{k}</svg>"),
            format!("<defs><g id=\"r\">{k}</g></defs><use class=\"n\" href=\"#r\"/>"),
            format!("<defs><symbol class=\"n\" id=\"s\">{k}</symbol></defs><use href=\"#s\"/>"),
        ]
    };
    for css in
        [".n{width:20px}", "g+.n,.n{height:20px}", ".n{inline-size:20px}", "@layer a{.n{width:2px}} .n{width:3px}"]
    {
        for body in bodies("") {
            // 分からない条件の中の層の名前は、別に断る
            assert_eq!(build(&svg(&text(css, &body))).is_ok(), !css.contains("@layer"), "{css} {body}");
        }
        for style in ["width:inherit", "block-size:inherit"] {
            for body in bodies(style) {
                assert_eq!(not_yet(&text(css, &body)), Later::Supports, "{css} {body}");
            }
        }
    }
    // 自分の大きさに効く要素は、受ける要素がなくても断る
    assert_eq!(not_yet(&text("rect{width:20px}", &kid(""))), Later::Supports);
    // 外側の svg・写しだけに当たる規則・写しだけが受ける大きさも断る
    let used = "<defs><g id=\"r\"><rect width=\"9\" height=\"9\"/></g></defs><use href=\"#r\"/>";
    assert_eq!(not_yet(&text("svg{width:9px}", &kid(""))), Later::Supports);
    let in_copy = "<defs><path/><rect id=\"r\" width=\"7\" height=\"9\"/></defs><use class=\"n\" href=\"#r\"/>";
    assert_eq!(not_yet(&text("rect:first-child{fill:red}", in_copy)), Later::Supports);
    let taken = text(".n{width:20px}", in_copy).replace("</style>", "rect:first-child{width:inherit}</style>");
    assert_eq!(not_yet(&taken), Later::Supports);
    assert!(build(&svg(&text(".n{width:20px}", in_copy))).is_ok() && build(&svg(&text(".n{fill:red}", used))).is_ok());
    // 使わない分からない大きさがあっても、受け継ぐ値が決まっていれば描く側に倒さない（どちらを受けるかは見分けない）
    let other = format!("<svg class=\"n\"/><svg width=\"20\" height=\"20\">{}</svg>", kid("width:inherit"));
    assert_eq!(not_yet(&text(".n{width:20px}", &other)), Later::Supports);
}

/// `use` に書いた枠の線を写しの根が `inherit` で受けるときも、描かない印の警告を付ける（文脈で照らし直した文書だけが写しの根を
/// 見分ける）。
#[test]
fn inherited_outlines_of_copies_are_warned() {
    let count = |css: &str, style: &str| {
        let text = svg(&format!(
            "<style>{css}</style><defs><rect id=\"r\" width=\"5\" height=\"5\" style=\"{style}\"/></defs><use href=\"#r\"/>"
        ));
        let d = crate::doc::parse(text.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
        d.report().warnings().filter(|w| w.kind == crate::report::WarningKind::IgnoredProperty).count()
    };
    assert_eq!(count("use{outline:2px solid red} g>rect{x:1px}", "outline:inherit"), 2);
    assert_eq!(count("use{outline:2px solid red} g>rect{x:1px}", ""), 1);
    // 層の順だけなら、写しのない文書と同じ
    assert_eq!(count(".q{x:1px} @layer a{.q{x:2px}}", "outline:inherit"), 0);
}

/// 入れ子の svg・use・symbol に CSS で書いた大きさは、その要素の大きさにはならないが、子の `inherit` は受ける（Chrome 159 と 432 の組で
/// 照らした）。
#[test]
fn css_sizes_of_nested_viewports_reach_children() {
    let size = |body: &str| {
        let t = build(&svg(body)).unwrap();
        // 入れ子の svg の切り取りの節（60 × 50）は飛ばす
        let b = t.nodes.as_slice().iter().map(|n| n.bounds).find(|b| b.x1 - b.x0 < 50.0).unwrap();
        (b.x1 - b.x0, b.y1 - b.y0)
    };
    let (v, kid) = ("writing-mode:vertical-rl;", "<rect id=\"r\" width=\"7\" height=\"9\" style=\"@:inherit\"/>");
    for (mode, own, take, want) in [
        ("", "width", "width", (20.0, 9.0)),
        ("", "height", "block-size", (7.0, 20.0)),
        ("", "inline-size", "width", (20.0, 9.0)),
        (v, "inline-size", "inline-size", (7.0, 20.0)),
        (v, "block-size", "width", (20.0, 9.0)),
        (v, "height", "inline-size", (7.0, 20.0)),
    ] {
        let (style, kid) = (format!("style=\"{mode}{own}:20px\""), kid.replace('@', take));
        for body in [
            format!("<svg width=\"60\" height=\"50\" {style}>{kid}</svg>"),
            format!("<defs>{kid}</defs><use href=\"#r\" {style}/>"),
            format!("<defs><symbol id=\"s\" {style}>{kid}</symbol></defs><use href=\"#s\"/>"),
        ] {
            assert_eq!(size(&body), want, "{body}");
        }
    }
    // 自分の大きさは属性のまま
    let clip = |style: &str| {
        pixels(&svg(&format!(
            "<svg width=\"10\" height=\"9\" style=\"{style}\"><rect width=\"50\" height=\"50\"/></svg>"
        )))
    };
    assert!(clip("") == clip("width:3px;height:4px") && clip("") == clip("writing-mode:tb;inline-size:3px"));
}

/// 参照の輪と `inherit` の入り混じる乱数の文書（[`random_reference_graphs_fit_the_build_estimate`]）。要素はどれも id を持ち、
/// use・feImage・filter・mask・clip-path・marker・pattern がどれを指してもよい（輪も自分も。先の要素も）。
struct Tangle {
    r: sumie_testkit::chacha::ChaCha,
    next: u64,
    ids: u64,
}

impl Tangle {
    /// clip-path・mask・filter の値（url・inherit・引けない url・2 つの url）。
    fn effect(&mut self, name: &str, url: &str, n: u64) -> String {
        let v = match self.r.below(12) {
            0..=4 => format!("url(#{url}{})", self.r.below(n)),
            5..=8 => "inherit".to_string(),
            9 => "url(#nai)".to_string(),
            10 if name == "filter" => format!("url(#{url}{}) url(#{url}{})", self.r.below(n), self.r.below(n)),
            _ => "none".to_string(),
        };
        if self.r.chance(1, 3) { format!(" style=\"{name}:{v}\"") } else { format!(" {name}=\"{v}\"") }
    }

    fn elem(&mut self, depth: u64, out: &mut String) {
        let id = self.next;
        self.next += 1;
        let kind = self.r.below(if depth >= 3 { 7 } else { 12 });
        let tag = match kind {
            0..=2 => "rect",
            3..=6 => "use",
            7..=10 => "g",
            _ => "svg",
        };
        out.push_str(&format!("<{tag} id=\"e{id}\""));
        match tag {
            "rect" => out.push_str(" width=\"9\" height=\"9\""),
            "use" => out.push_str(&format!(" href=\"#e{}\"", self.r.below(self.ids))),
            _ => {}
        }
        match self.r.below(16) {
            0..=6 => out.push_str(&self.effect("filter", "f", 3)),
            7 => out.push_str(&self.effect("mask", "m", 1)),
            8 => out.push_str(&self.effect("clip-path", "c", 1)),
            9 => out.push_str(" display=\"contents\""),
            10 => out.push_str(" fill=\"url(#p0)\""),
            11 if tag == "rect" => out.push_str(" stroke=\"url(#p0)\""),
            _ => {}
        }
        if self.r.chance(1, 4) {
            out.push_str(&format!(" class=\"k{}\"", self.r.below(2)));
        }
        if tag == "g" || tag == "svg" {
            out.push('>');
            for _ in 0..self.r.range(1, 3) {
                self.elem(depth + 1, out);
            }
            out.push_str(&format!("</{tag}>"));
        } else {
            out.push_str("/>");
        }
    }

    fn filter(&mut self, i: u64, out: &mut String) {
        out.push_str(&format!("<filter id=\"f{i}\">"));
        for _ in 0..self.r.range(1, 2) {
            if self.r.chance(4, 5) {
                out.push_str(&format!("<feImage href=\"#e{}\"/>", self.r.below(self.ids)));
            } else {
                out.push_str("<feOffset dx=\"1\"/>");
            }
        }
        out.push_str("</filter>");
    }

    fn document(seed: u64) -> String {
        let mut t = Tangle { r: sumie_testkit::chacha::ChaCha::from_u64(seed), next: 0, ids: 9 };
        let mut parts: Vec<String> = Vec::new();
        for i in 0..3 {
            let mut s = String::new();
            t.filter(i, &mut s);
            parts.push(s);
        }
        for (i, open, close) in [
            (0, "<mask id=\"m0\">", "</mask>"),
            (1, "<clipPath id=\"c0\">", "</clipPath>"),
            (2, "<pattern id=\"p0\" width=\"9\" height=\"9\" patternUnits=\"userSpaceOnUse\">", "</pattern>"),
        ] {
            if t.r.chance(1 + i / 2, 3) {
                let mut s = open.to_string();
                t.elem(2, &mut s);
                s.push_str(close);
                parts.push(s);
            }
        }
        while t.next < t.ids {
            let mut s = String::new();
            t.elem(0, &mut s);
            if t.r.chance(1, 2) {
                s = format!("<defs>{s}</defs>");
            }
            parts.push(s);
        }
        // 並びを混ぜる（参照の段が輪を切る辺は、たどる順で決まる）
        for i in (1..parts.len()).rev() {
            let j = t.r.below(i as u64 + 1) as usize;
            parts.swap(i, j);
        }
        let rules = ["defs rect", "g>use", ".k0", "g rect", "use", "defs .k1", "svg>g"];
        let mut style = String::new();
        for _ in 0..t.r.below(3) {
            let sel = rules[t.r.below(rules.len() as u64) as usize];
            let v = if t.r.chance(1, 2) { "inherit".to_string() } else { format!("url(#f{})", t.r.below(3)) };
            style.push_str(&format!("{sel}{{filter:{v}}}"));
        }
        let style = if style.is_empty() { style } else { format!("<style>{style}</style>") };
        svg(&format!("{style}{}", parts.concat()))
    }
}

/// 参照の輪と `inherit` の入り混じる乱数の文書で、見積もりの通った木が見積もりの内で作れて描ける（平らにする段が輪を回り続けない。
/// M5 の単位 S が見つけた 2 つの形。確かめは `fuzzing::render_ops`：範囲の一致・見積もり ≥ 実際も）。
#[test]
fn random_reference_graphs_fit_the_build_estimate() {
    let count: u64 = std::env::var("SUMIE_TANGLES").ok().and_then(|x| x.parse().ok()).unwrap_or(4000);
    let (mut built, mut later) = (0u64, 0u64);
    for seed in 0..count {
        let src = Tangle::document(seed);
        let d = crate::doc::parse(src.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
        match d.build(&crate::Resources::NONE, &Never) {
            Ok(_) => built += 1,
            Err(Error::Unsupported(_)) => later += 1,
            Err(e) => panic!("{seed}: {e:?}: {src}"),
        }
        let mut data = vec![(seed % 4) as u8, seed as u8, (seed / 7) as u8, (seed / 49) as u8];
        data.extend_from_slice(src.as_bytes());
        assert_eq!(crate::fuzzing::render_ops(&data).check, crate::fuzzing::Check::Ok, "{seed}: {src}");
    }
    assert!(built > count / 2 && later > 0, "{built} {later}");
}

/// use の中身が `inherit` で受け継ぐ filter は、use の filter を輪として切ったなら効かない（M5 の単位 S が見つけた形：中身の要素の
/// 辺だけを見て filter を掛け、平らにする段が輪を回り続けて `Limit` で断っていた）。一方の文脈だけの輪は、使えばまだ描かない。
#[test]
fn filters_cut_on_a_use_are_cut_in_its_content() {
    let f = "<filter id=\"f\"><feImage href=\"#g\"/></filter>";
    let s = "<defs><g id=\"s\" filter=\"inherit\"><rect id=\"r\" width=\"20\" height=\"20\" filter=\"inherit\"/></g></defs>";
    let count = |t: &Tree| t.fuses.as_slice().len();
    // g の中の use は輪（f → g → use → f）として切る：中身の s と r も filter を掛けない。g を描く filter は 1 つ
    let t = build(&svg(&format!(
        "{f}{s}<g id=\"g\"><use href=\"#s\" filter=\"url(#f)\"/></g><rect y=\"24\" width=\"20\" height=\"20\" filter=\"url(#f)\"/>"
    )))
    .unwrap();
    assert_eq!(count(&t), 1);
    // 輪でない use の中身は、受け継いだ filter を掛ける（use・s・r の 3 つ）
    let t = build(&svg(&format!(
        "<filter id=\"f\"><feOffset/></filter>{s}<g id=\"g\"><use href=\"#s\" filter=\"url(#f)\"/></g>"
    )))
    .unwrap();
    assert_eq!(count(&t), 3);
    // 切った use の中の use の中身も
    let t = build(&svg(&format!(
        "{f}{s}<defs><use id=\"u\" href=\"#s\" filter=\"inherit\"/></defs>\
         <g id=\"g\"><use href=\"#u\" filter=\"url(#f)\"/></g><rect y=\"24\" width=\"20\" height=\"20\" filter=\"url(#f)\"/>"
    )))
    .unwrap();
    assert_eq!(count(&t), 1);
    // 中身の要素が文書の中では別の filter を受け継いでいても、use の中では use の値の印で決める
    let t = build(&svg(&format!(
        "{f}<filter id=\"o\"><feOffset/></filter><defs><g filter=\"url(#o)\"><rect id=\"r\" width=\"20\" height=\"20\" filter=\"inherit\"/></g></defs>\
         <g id=\"g\"><use href=\"#r\" filter=\"url(#f)\"/></g><rect y=\"24\" width=\"20\" height=\"20\" filter=\"url(#f)\"/>"
    )))
    .unwrap();
    assert_eq!(count(&t), 1);
    // 規則の値は文書の中だけで輪になり、属性の値は影の木だけで効く：今の文脈の並びが分からないので、使えばまだ描かない
    let mixed = |body: &str| {
        svg(&format!(
            "<style>defs rect{{filter:url(#f)}}</style><filter id=\"f\"><feImage href=\"#s\"/></filter>{body}\
             <use href=\"#s\" x=\"24\"/><defs><rect id=\"s\" width=\"20\" height=\"20\" filter=\"url(#nai)\"/></defs>"
        ))
    };
    let r = build(&mixed("<rect y=\"24\" width=\"20\" height=\"20\" filter=\"url(#f)\"/>"));
    assert!(
        matches!(&r, Err(Error::Unsupported(u)) if u.feature == Feature::NotYet(Later::Filter)),
        "{:?}",
        r.as_ref().map(|_| ())
    );
    // 使わなければ描く
    assert!(build(&mixed("")).is_ok());
}

/// 型紙の中身の節の写し（平らにする段が足す）と、中身のない filter の群に置く描かない節も、木の大きさの見積もりに入る。型紙の
/// 種類・入れ子 × 中身 × 参照の数 × 中身の数（置き場の伸ばしの前後）で確かめる（M5 の単位 S が見つけた不足。ADR-247 (3)）。
#[test]
fn template_copies_are_in_the_result_estimate() {
    let defs = "<linearGradient id=\"k\"><stop/><stop offset=\"1\" stop-color=\"red\"/></linearGradient>\
                <filter id=\"e\"><feFlood/></filter><defs><path id=\"s\" d=\"M1 1h3v4h-3z\"/></defs>\
                <pattern id=\"q\" width=\"9\" height=\"9\"><path d=\"M0 0h5v5z\"/></pattern>\
                <mask id=\"n\"><rect width=\"9\" height=\"9\" fill=\"#fff\"/></mask>\
                <clipPath id=\"d\"><rect width=\"9\" height=\"9\"/></clipPath>";
    let contents = [
        "<path d=\"M1 1h3v4h-3z\"/>",
        "<path d=\"M1 1h3v4h-3z\" fill=\"url(#k)\" stroke=\"url(#k)\"/>",
        "<path d=\"M1 1h3v4h-3z\" fill=\"url(#q)\"/>",
        "<use href=\"#s\"/>",
        "<use href=\"#s\" fill=\"url(#q)\"/>",
        "<g filter=\"url(#e)\"/>",
        "<g filter=\"url(#e) blur(1px)\"/>",
        "<rect width=\"4\" height=\"4\" mask=\"url(#n)\"/>",
        "<rect width=\"4\" height=\"4\" clip-path=\"url(#d)\"/>",
        "<rect width=\"4\" height=\"4\" style=\"clip-path:inset(1px)\"/>",
    ];
    // （中身の入れ物, 使う要素 1 つ）
    let holders = [
        (
            "<pattern id=\"o\" width=\"8\" height=\"20\">@</pattern>",
            "<rect width=\"17\" height=\"14\" fill=\"url(#o)\"/>",
        ),
        (
            "<pattern id=\"p\" width=\"8\" height=\"20\">@</pattern><pattern id=\"o\" href=\"#p\"/>",
            "<rect width=\"17\" height=\"14\" stroke=\"url(#o)\"/>",
        ),
        (
            "<pattern id=\"p\" width=\"8\" height=\"20\">@</pattern>\
             <pattern id=\"o\" width=\"8\" height=\"8\"><rect width=\"9\" height=\"9\" fill=\"url(#p)\"/></pattern>",
            "<rect width=\"17\" height=\"14\" fill=\"url(#o)\"/>",
        ),
        (
            "<marker id=\"o\" markerWidth=\"9\" markerHeight=\"9\">@</marker>",
            "<path d=\"M1 1h9\" marker-start=\"url(#o)\"/>",
        ),
        (
            "<marker id=\"o\" markerWidth=\"9\" markerHeight=\"9\">@</marker>",
            "<use href=\"#n\" marker-end=\"url(#o)\"/>",
        ),
        (
            "<defs><rect id=\"t\" width=\"9\" height=\"9\"/></defs><marker id=\"o\" markerWidth=\"9\" markerHeight=\"9\">@</marker>",
            "<use href=\"#t\" marker-start=\"url(#o)\"/>",
        ),
        ("<mask id=\"o\">@</mask>", "<rect width=\"17\" height=\"14\" mask=\"url(#o)\"/>"),
        ("<clipPath id=\"o\">@</clipPath>", "<rect width=\"17\" height=\"14\" clip-path=\"url(#o)\"/>"),
        (
            "<defs><g id=\"i\">@</g></defs><filter id=\"o\"><feImage href=\"#i\"/></filter>",
            "<rect width=\"17\" height=\"14\" filter=\"url(#o)\"/>",
        ),
        (
            "<mask id=\"m\">@</mask><pattern id=\"o\" width=\"8\" height=\"8\"><rect width=\"9\" height=\"9\" mask=\"url(#m)\"/></pattern>",
            "<rect width=\"17\" height=\"14\" fill=\"url(#o)\"/>",
        ),
        (
            "<pattern id=\"p\" width=\"8\" height=\"8\">@</pattern><mask id=\"o\"><rect width=\"9\" height=\"9\" fill=\"url(#p)\"/></mask>",
            "<rect width=\"17\" height=\"14\" mask=\"url(#o)\"/>",
        ),
    ];
    let (mut n, mut bad) = (0u32, Vec::new());
    for (h, (holder, user)) in holders.iter().enumerate() {
        for (c, content) in contents.iter().enumerate() {
            for refs in [1usize, 2, 3] {
                for count in [1usize, 2, 3, 4, 5, 7, 8, 9, 16, 17, 33, 65, 130] {
                    let src =
                        svg(&format!("{defs}{}{}", holder.replace('@', &content.repeat(count)), user.repeat(refs)));
                    let d = crate::doc::parse(src.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
                    let e = d.estimate_build_watch(&crate::Resources::NONE, &Never, &mut Watch::default()).unwrap();
                    let b = crate::budget::Budget::new(crate::error::Stage::Build, u64::MAX, u64::MAX, &Never);
                    let Ok(t) = super::build_tree(&d, &crate::Resources::NONE, &b) else { continue };
                    let w = Watch::of(&b);
                    n += 1;
                    let nodes = t.nodes.len() as u64;
                    assert!(nodes <= d.refs.weights.nodes, "節 {nodes} > {}: {src}", d.refs.weights.nodes);
                    if t.held_bytes() > e.result_bytes || w.peak > e.peak_bytes || w.work > e.work {
                        bad.push((
                            h,
                            c,
                            refs,
                            count,
                            t.held_bytes(),
                            e.result_bytes,
                            w.peak,
                            e.peak_bytes,
                            w.work,
                            e.work,
                        ));
                    }
                }
            }
        }
    }
    assert!(n >= 4000, "{n}");
    let kinds: std::collections::BTreeSet<_> = bad.iter().map(|b| (b.0, b.1)).collect();
    assert!(bad.is_empty(), "{} / {n} 件 {kinds:?} {:?}", bad.len(), bad.iter().take(6).collect::<Vec<_>>());
}

/// 自分の子を持つ pattern が属性だけを受け継ぐ href の先の中身も、型紙として 1 度作るので、木を作る段の見積もりに入る。先の中身が、
/// その pattern で塗った図形を参照していても（輪とみない辺なので、数えの途中の節に戻る）欠けない（ADR-247 (6)）。
#[test]
fn contents_behind_attribute_only_hrefs_are_counted() {
    let holders = [
        // 1 段・2 段続く・途中の pattern が先の中身を受け継ぐ
        "<pattern id=\"a\" @>%</pattern><pattern id=\"o\" href=\"#a\"><rect/></pattern>",
        "<pattern id=\"a\" @>%</pattern><pattern id=\"b\" href=\"#a\">%</pattern><pattern id=\"o\" href=\"#b\"><rect/></pattern>",
        "<pattern id=\"a\" @>%</pattern><pattern id=\"b\" href=\"#a\"/><pattern id=\"o\" href=\"#b\"><rect/></pattern>",
    ];
    let users = [
        "<rect width=\"20\" height=\"20\" fill=\"url(#o)\"/>",
        "<g filter=\"url(#f)\"><rect width=\"20\" height=\"20\" stroke=\"url(#o)\"/></g>",
    ];
    let mut n = 0u32;
    for holder in holders {
        for user in users {
            for count in [1usize, 2, 8, 30, 100] {
                // 中身が使い手の群を参照する（輪に見える形）・しない
                for inner in ["<use href=\"#g\"/>", "<rect width=\"3\" height=\"3\" filter=\"url(#f)\"/>"] {
                    let defs = holder
                        .replace('@', "patternUnits=\"userSpaceOnUse\" width=\"9\" height=\"9\"")
                        .replace('%', &inner.repeat(count));
                    let rects = "<rect width=\"3\" height=\"3\"/>".repeat(count);
                    let src = svg(&format!(
                        "<filter id=\"f\"><feOffset/></filter><defs>{defs}</defs><g id=\"g\">{user}{rects}</g>"
                    ));
                    let d = crate::doc::parse(src.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
                    let e = d.estimate_build_watch(&crate::Resources::NONE, &Never, &mut Watch::default()).unwrap();
                    let b = crate::budget::Budget::new(crate::error::Stage::Build, u64::MAX, u64::MAX, &Never);
                    let t = super::build_tree(&d, &crate::Resources::NONE, &b).unwrap();
                    let w = Watch::of(&b);
                    n += 1;
                    let nodes = t.nodes.len() as u64;
                    assert!(nodes <= d.refs.weights.nodes, "節 {nodes} > {}: {holder} {count}", d.refs.weights.nodes);
                    assert!(
                        t.held_bytes() <= e.result_bytes,
                        "{} > {}: {holder} {count}",
                        t.held_bytes(),
                        e.result_bytes
                    );
                    assert!(w.peak <= e.peak_bytes, "{} > {}: {holder} {count}", w.peak, e.peak_bytes);
                    assert!(w.work <= e.work, "{} > {}: {holder} {count}", w.work, e.work);
                }
            }
        }
    }
    assert_eq!(n, 3 * 2 * 5 * 2);
}

/// 印を読んだ回数を数える（立てない）。
pub(super) struct Polls(std::sync::atomic::AtomicU64);
impl Polls {
    pub(super) fn new() -> Polls {
        Polls(std::sync::atomic::AtomicU64::new(0))
    }

    /// 印を読んだ回数の分の手間（続きの 1 回の間を足す）。
    pub(super) fn seen(&self) -> u64 {
        (self.0.load(std::sync::atomic::Ordering::Relaxed) + 1) * crate::budget::CANCEL_INTERVAL
    }
}
impl crate::cancel::Cancel for Polls {
    fn cancelled(&self) -> bool {
        self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        false
    }
}

/// 木を作るたどりは、描かない要素の計算した値を作る分も中止の印を多く読む（`var()` の 4 回目のレビュー）。
#[test]
fn undrawn_elements_are_polled() {
    let count = 10_000u64;
    let src = svg(&"<e/>".repeat(count as usize));
    let d = crate::doc::parse(src.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
    let (polls, mut w) = (Polls::new(), Watch::default());
    d.build_watch(&crate::Resources::NONE, &polls, &mut w).unwrap();
    let work = w.work + count * crate::cost::COMPUTED;
    assert!(polls.seen() >= work, "{} < {work}", polls.seen());
}
