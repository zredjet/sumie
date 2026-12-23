#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use super::*;
use crate::cancel::Never;
use crate::style::ParseOptions;

/// id ごとの（辺の行き先の id と種類・取り除いたか）。
type EdgeRows = Vec<(String, Vec<(String, u8, bool)>)>;

/// 文書を読み、辺と、描かない要素の id と、展開の数と輪の警告の数。
fn run(body: &str) -> (EdgeRows, Vec<String>, u64, usize) {
    let svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" width=\"10\" height=\"10\">{body}</svg>"
    );
    let d = crate::doc::parse(svg.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
    let doc = d.xml();
    let input = svg.as_bytes();
    let b = Budget::new(crate::error::Stage::Parse, u64::MAX, u64::MAX, &Never);
    let id_of = |n: u32| {
        doc.attr(input, doc.node(n).unwrap(), NS_NONE, b"id", &b)
            .unwrap()
            .map(|v| String::from_utf8_lossy(v).to_string())
            .unwrap_or_else(|| String::from_utf8_lossy(doc.node(n).unwrap().local.of(input)).to_string())
    };
    let refs = d.refs();
    let mut edges = Vec::new();
    let mut hidden = Vec::new();
    for (i, n) in doc.nodes.as_slice().iter().enumerate() {
        if n.kind != KIND_ELEMENT {
            continue;
        }
        // 並びの節（XML の節の数から後ろ）への辺は、並びの参照先に開いて見る（取り除いた印はどちらかの辺）
        let mut es: Vec<(String, u8, bool)> = Vec::new();
        for e in refs.of(i as u32) {
            if (e.target as usize) < doc.nodes.len() {
                es.push((id_of(e.target), e.kind, e.removed != 0));
            } else {
                for f in refs.of(e.target) {
                    es.push((id_of(f.target), e.kind, e.removed != 0 || f.removed != 0));
                }
            }
        }
        if !es.is_empty() {
            edges.push((id_of(i as u32), es));
        }
        if refs.hidden.as_slice()[i] != 0 {
            hidden.push(id_of(i as u32));
        }
    }
    let cycles = d.report().warnings().filter(|w| w.kind == crate::report::WarningKind::ReferenceCycle).count();
    (edges, hidden, refs.instances, cycles)
}

#[test]
fn edges_by_kind_and_inheritance() {
    let (edges, _, _, cycles) = run(
        r##"<defs><linearGradient id="g"/><pattern id="p"><rect id="pr"/></pattern><clipPath id="c"/><mask id="m"/><filter id="f"/><marker id="mk"/></defs>
        <g id="grp" fill="url(#g)" style="stroke: url('#p') red"><rect id="r1"/><path id="p1" marker-start="url(#mk)"/><g fill="inherit"><circle id="c1" fill="initial"/></g></g>
        <rect id="r2" clip-path="url(#c)" mask="url(#m)" style="filter: url(#f) blur(1px) url(#nope)"/><use id="u" xlink:href="#r2"/>"##,
    );
    let get = |id: &str| edges.iter().find(|(i, _)| i == id).map(|(_, e)| e.clone()).unwrap_or_default();
    // 受け継いだ塗りは塗る要素から（g からは張らない）
    assert!(get("grp").is_empty());
    assert_eq!(get("r1"), [("g".into(), EDGE_FILL, false), ("p".into(), EDGE_STROKE, false)]);
    assert_eq!(
        get("p1"),
        // marker の辺を塗りの辺より先に張る（展開の数の倍率のため）
        [("mk".into(), EDGE_MARKER_START, false), ("g".into(), EDGE_FILL, false), ("p".into(), EDGE_STROKE, false)]
    );
    // initial は受け継ぎを切る
    assert_eq!(get("c1"), [("p".into(), EDGE_STROKE, false)]);
    // 辺はプロパティの番号の順（clip-path・filter・mask）
    assert_eq!(
        get("r2"),
        [("c".into(), EDGE_CLIP, false), ("f".into(), EDGE_FILTER, false), ("m".into(), EDGE_MASK, false)]
    );
    assert_eq!(get("u"), [("r2".into(), EDGE_USE, false)]);
    assert_eq!(cycles, 0);
}

#[test]
fn cycles_are_cut_once() {
    // 自分を指す use、祖先を指す use、pattern の中身が祖先から受け継いだ塗りで自分を描く
    let (edges, _, _, cycles) = run(r##"<use id="u0" href="#u0"/><g id="a"><use id="u1" href="#a"/></g>
        <g fill="url(#p)"><pattern id="p"><rect id="pr"/></pattern></g>"##);
    let get = |id: &str| edges.iter().find(|(i, _)| i == id).map(|(_, e)| e.clone()).unwrap_or_default();
    assert_eq!(get("u0"), [("u0".into(), EDGE_USE, true)]);
    assert_eq!(get("u1"), [("a".into(), EDGE_USE, true)]);
    assert_eq!(get("pr"), [("p".into(), EDGE_FILL, true)]);
    assert_eq!(cycles, 3);
    // 参照の辺で先に入った子に、子の辺で戻る輪（参照の辺を取り除く）
    let (edges, _, _, cycles) = run(
        r##"<use id="u0" href="#C"/><g id="P"><g id="C"><use id="uc" href="#X"/></g></g><g id="X"><use id="ux" href="#P"/></g>"##,
    );
    let removed: usize = edges.iter().map(|(_, e)| e.iter().filter(|x| x.2).count()).sum();
    assert_eq!(removed, 1);
    assert_eq!(cycles, 1);
}

#[test]
fn instances_count_expansions() {
    // use の爆弾：10 段 × 2 倍
    let mut body = String::from("<rect id=\"l0\"/>");
    for k in 1..=10 {
        body.push_str(&format!("<g id=\"l{k}\"><use href=\"#l{}\"/><use href=\"#l{}\"/></g>", k - 1, k - 1));
    }
    let (_, _, instances, _) = run(&body);
    assert!(instances > 2048, "{instances}");
    // defs の中の use の鎖は、描く参照の分だけ数える（n² にしない）。参照されない defs の中身は数えない
    let mut chain = String::from("<defs><rect id=\"c0\"/>");
    for k in 1..=1000 {
        chain.push_str(&format!("<g id=\"c{k}\"><use href=\"#c{}\"/></g>", k - 1));
    }
    chain.push_str("</defs>");
    let (_, _, unused, _) = run(&chain);
    assert_eq!(unused, 2, "根と defs");
    let (_, _, used, _) = run(&format!("{chain}<use href=\"#c1000\"/>"));
    // 根・defs・use と、c1000 から c1 までの g と use の 2 つずつ・c0
    assert_eq!(used, 3 + 2 * 1000 + 1);
    // symbol は use から入ったときだけ中身を数える
    let (_, _, a, _) = run(r##"<symbol id="s"><rect/><rect/></symbol>"##);
    let (_, _, b, _) = run(r##"<symbol id="s"><rect/><rect/></symbol><use href="#s"/><use href="#s"/>"##);
    // use は自分と、symbol と中身の 3 つ
    assert_eq!((a, b), (2, 2 + 2 * (1 + 3)));
    // グラデーションへの塗りは中身を数えない
    let (_, _, a, _) = run(r##"<linearGradient id="g"><stop/><stop/></linearGradient><rect fill="url(#g)"/>"##);
    let (_, _, b, _) = run(r##"<linearGradient id="g"><stop/><stop/></linearGradient><rect/>"##);
    assert_eq!(a, b);
}

#[test]
fn switch_and_conditions() {
    let (_, hidden, _, _) = run(
        r##"<switch><desc id="d"/><rect id="fr" systemLanguage="fr"/><rect id="en" systemLanguage="de, en-US"/><rect id="late"/></switch>
        <rect id="ext" requiredExtensions=""/><g id="g" systemLanguage="ja"><rect id="inner"/></g><rect id="feat" requiredFeatures="http://www.w3.org/TR/SVG11/feature#Shape"/>"##,
    );
    // 印は自分のものだけ（g の中の inner は、たどる側が g から受け継ぐ）。switch は条件の属性を持たない desc を選ぶので、
    // 後ろの子はみな選ばれない（Chrome と同じ。ADR-103）
    assert_eq!(hidden, ["fr", "en", "late", "ext", "g"]);
    let (_, hidden, _, _) = run(
        r##"<switch><rect id="fr" systemLanguage="fr"/><rect id="en" systemLanguage="de, en-US"/><rect id="late"/></switch>"##,
    );
    assert_eq!(hidden, ["fr", "late"]);
}

/// switch は foreignObject を選ばない（draw.io の書き出しの代わりの中身。ADR-78 (6)）。
#[test]
fn switch_skips_foreign_object() {
    let (_, hidden, _, _) = run(
        r##"<switch><foreignObject id="fo" requiredFeatures="http://www.w3.org/TR/SVG11/feature#Extensibility"><p xmlns="http://www.w3.org/1999/xhtml">x</p></foreignObject><text id="t">x</text><rect id="r"/></switch>"##,
    );
    assert!(!hidden.contains(&"t".to_string()), "{hidden:?}");
    assert!(hidden.contains(&"r".to_string()), "{hidden:?}");
}

/// 受け継がない参照（clip-path・mask・filter）の `inherit` は親の辺を写す（輪を見落とさず、展開を数え漏らさない。文書の
/// 1 回目のレビュー）。
#[test]
fn inherit_of_non_inherited_references() {
    let (edges, _, _, cycles) =
        run(r##"<g id="g" clip-path="url(#c)"><clipPath id="c" clip-path="inherit"><rect/></clipPath></g>"##);
    let get = |id: &str| edges.iter().find(|(i, _)| i == id).map(|(_, e)| e.clone()).unwrap_or_default();
    assert_eq!(get("c"), [("c".into(), EDGE_CLIP, true)]);
    assert_eq!(cycles, 1);
    let (_, _, _, cycles) = run(r##"<g filter="url(#f)"><filter id="f" filter="inherit"/></g>"##);
    assert_eq!(cycles, 1);
    let rects: String = (0..100).map(|_| "<rect/>").collect();
    let mask = format!("<defs><mask id=\"m\">{rects}</mask></defs>");
    let (_, _, plain, _) = run(&format!("{mask}<g mask=\"url(#m)\"><g><g/></g></g>"));
    let (_, _, inherited, _) =
        run(&format!("{mask}<g mask=\"url(#m)\"><g mask=\"inherit\"><g mask=\"inherit\"/></g></g>"));
    assert!(inherited >= plain + 200, "{plain} → {inherited}");
}

/// 種類の合わない参照先（塗りに g、clip-path に rect、グラデーションの href に pattern など）は辺にせず、輪にしない
/// （文書の 1 回目のレビュー。ADR-78 (8)）。
#[test]
fn wrong_kind_targets_make_no_edges() {
    for body in [
        r##"<g id="x"><use id="u1" href="#top"/></g><g id="top"><rect fill="url(#x) red"/></g>"##,
        r##"<g id="g"><rect fill="url(#g)"/></g>"##,
        r##"<g id="g"><rect clip-path="url(#g)" mask="url(#g)" filter="url(#g)"/></g>"##,
        r##"<g id="g"><path d="M0 0" marker-start="url(#g)"/></g>"##,
        r##"<pattern id="p"><linearGradient id="l" href="#p"/><rect fill="url(#l)"/></pattern>"##,
    ] {
        let (_, _, _, cycles) = run(body);
        assert_eq!(cycles, 0, "{body}");
    }
    // 種類が合えば今までどおり輪
    let (_, _, _, cycles) = run(r##"<pattern id="p"><rect fill="url(#p)"/></pattern>"##);
    assert_eq!(cycles, 1);
}

/// filter の href は辺にしない（Chrome はたどらない。M4 の単位 B・ADR-198 (4)(g)）：輪にも、外を指す読まなかった参照にもならない。
#[test]
fn filter_href_is_not_followed() {
    let (edges, _, _, cycles) = run(
        r##"<filter id="a" href="#b"/><filter id="b" xlink:href="#a"/><filter id="c" href="x.svg#f"/><rect id="r" filter="url(#a)"/>"##,
    );
    assert_eq!(cycles, 0);
    assert!(edges.iter().all(|(id, _)| id == "r"), "{edges:?}");
    let d = crate::doc::parse(
        br##"<svg xmlns="http://www.w3.org/2000/svg"><filter id="c" href="x.svg#f"/><rect filter="url(#c)"/></svg>"##,
        &ParseOptions::DEFAULT,
        &Never,
    )
    .unwrap();
    assert_eq!(d.report().unread_refs().count(), 0);
}

/// `-webkit-filter` は filter の別名なので、その url は filter と同じ辺になり、輪も見つける（属性でなく CSS の宣言だけ）。
#[test]
fn webkit_filter_url_is_a_filter_edge() {
    let (_, _, _, cycles) =
        run(r##"<filter id="f"><feImage href="#r"/></filter><rect id="r" style="-webkit-filter: url(#f)"/>"##);
    assert_eq!(cycles, 1);
    let (_, _, _, cycles) = run(
        r##"<style>#r { -webkit-filter: url(#f) }</style><filter id="f"><feImage href="#r"/></filter><rect id="r"/>"##,
    );
    assert_eq!(cycles, 1);
    // 後ろの宣言が勝てば辺はない
    let (_, _, _, cycles) = run(
        r##"<filter id="f"><feImage href="#r"/></filter><rect id="r" style="filter: url(#f); -webkit-filter: none"/>"##,
    );
    assert_eq!(cycles, 0);
}

/// 子の辺で戻る輪を 1 度の歩きでまとめて取り除く。手間は輪の数におおよそ比例する（直す前は 4,000 個で 2.4 億単位・
/// 12,000 個で手間の上限。文書の 1 回目のレビュー）。
#[test]
fn many_child_edge_cycles_in_one_pass() {
    let work = |k: usize| {
        let svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\"><use href=\"#c\"/><g id=\"top\"><g id=\"c\">{}</g></g></svg>",
            "<use href=\"#top\"/>".repeat(k)
        );
        let e = crate::doc::estimate_parse(svg.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
        let d = crate::doc::parse(svg.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
        let cycles = d.report().warnings().filter(|w| w.kind == crate::report::WarningKind::ReferenceCycle).count();
        (e.work, cycles)
    };
    let (a, ca) = work(2_000);
    let (b, cb) = work(4_000);
    assert_eq!((ca, cb), (2_000, 4_000));
    assert!(b < a * 3, "{a} → {b}");
}

/// use の中身は use から塗りと marker を受け継ぐので、use の塗りの参照先は中身の塗る要素の数の倍で数える（文書の 2 回目の
/// レビュー：数え漏らすと展開の爆弾が estimate_build を抜ける）。
#[test]
fn use_inherited_paints_multiply() {
    let rects: String = (0..10).map(|_| "<rect/>").collect();
    let mut body = format!("<defs><g id=\"g\">{rects}</g><pattern id=\"p0\"><rect/></pattern>");
    for k in 1..=8 {
        body.push_str(&format!("<pattern id=\"p{k}\"><use href=\"#g\" fill=\"url(#p{})\"/></pattern>", k - 1));
    }
    body.push_str("</defs><rect fill=\"url(#p8)\"/>");
    let (_, _, with_use, _) = run(&body);
    // use を書かずに同じ形（g の中の rect が受け継ぐ）
    let mut body = "<defs><pattern id=\"p0\"><rect/></pattern>".to_string();
    for k in 1..=8 {
        body.push_str(&format!("<pattern id=\"p{k}\"><g fill=\"url(#p{})\">{rects}</g></pattern>", k - 1));
    }
    body.push_str("</defs><rect fill=\"url(#p8)\"/>");
    let (_, _, direct, _) = run(&body);
    assert!(with_use >= direct / 2 && direct > 100_000_000, "{with_use} {direct}");
    // marker も中身の marker を付ける要素の数の倍
    let paths: String = (0..100).map(|_| "<path d=\"M0 0L1 1\"/>").collect();
    let mk: String = (0..100).map(|_| "<rect/>").collect();
    let (_, _, m, _) = run(&format!(
        "<defs><g id=\"g\">{paths}</g><marker id=\"k\">{mk}</marker></defs><use href=\"#g\" marker-end=\"url(#k)\"/>"
    ));
    assert!(m > 100 * 100, "{m}");
}

/// 展開の数は u64 の手前で止め（数え終えていない印と重ならない）、倍々の 100 段でも読む段は手間を使い切らない（文書の
/// 2 回目のレビュー）。
#[test]
fn saturated_counts_are_not_recounted() {
    let mut body = String::from("<defs><rect id=\"l0\"/>");
    for k in 1..=100 {
        body.push_str(&format!("<g id=\"l{k}\"><use href=\"#l{p}\"/><use href=\"#l{p}\"/></g>", p = k - 1));
    }
    body.push_str("</defs><use href=\"#l100\"/>");
    let svg = format!("<svg xmlns=\"http://www.w3.org/2000/svg\">{body}</svg>");
    let e = crate::doc::estimate_parse(svg.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
    assert!(e.work < 10_000_000, "{}", e.work);
    let d = crate::doc::parse(svg.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
    assert!(
        matches!(d.estimate_build(&crate::Resources::NONE, &Never), Err(crate::error::Error::Limit(l)) if l.resource == crate::error::Resource::Instances)
    );
}

/// P の子が多く、Q が深い形の輪も 1 度の歩きで取り除き、手間が節と辺の数に比例する（文書の 2 回目・3 回目のレビュー）。
#[test]
fn many_cycles_with_deep_chains_are_linear() {
    let work = |k: usize, d: usize| {
        let uses: String = (0..k).map(|i| format!("<use href=\"#c{i}\"/>")).collect();
        let inner: String = (0..k).map(|i| format!("<use id=\"c{i}\" href=\"#Q\"/>")).collect();
        let svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\">{uses}<g id=\"Q\">{}<g id=\"P\">{inner}</g>{}</g></svg>",
            "<g>".repeat(d),
            "</g>".repeat(d)
        );
        crate::doc::estimate_parse(svg.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap().work
    };
    let (a, b) = (work(1_000, 500), work(2_000, 500));
    assert!(b < a * 3, "{a} → {b}");
    // 深さを倍にしても手間は倍ほど（K × D に伸びない）
    let c = work(2_000, 1_000);
    assert!(c < b * 3 && c < 20_000_000, "{b} → {c}");
}

/// 受け継がない参照の並びは値ごとに 1 つの節で共有する（inherit は親の並びを指す。辺と確保が要素の数と値の長さの和に
/// 比例する。文書の 2 回目のレビュー）。
#[test]
fn reference_lists_are_shared() {
    let peak = |svg: String| crate::doc::estimate_parse(svg.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
    let filters: String = (0..2_000).map(|i| format!("<filter id=\"f{i}\"/>")).collect();
    let urls: String = (0..2_000).map(|i| format!("url(#f{i}) ")).collect();
    let e = peak(format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\"><style>g g{{filter:inherit}}</style>{filters}<g style=\"filter:{urls}\">{}{}</g></svg>",
        "<g>".repeat(500),
        "</g>".repeat(500)
    ));
    assert!(e.peak_bytes < 8 << 20, "{}", e.peak_bytes);
    let e = peak(format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\"><style>rect{{filter:{}}}</style><filter id=\"f\"/>{}</svg>",
        "url(#f) ".repeat(5_000),
        "<rect/>".repeat(5_000)
    ));
    assert!(e.work < 100_000_000, "{}", e.work);
    // 並びの輪も見つける（要素の辺を取り除く）
    let (edges, _, _, cycles) = run(
        r##"<style>.a{filter:url(#f)}</style><filter id="f"><feImage id="i" class="a"/></filter><rect id="r" class="a"/>"##,
    );
    assert_eq!(cycles, 1);
    let get = |id: &str| edges.iter().find(|(i, _)| i == id).map(|(_, e)| e.clone()).unwrap_or_default();
    assert_eq!(get("r"), [("f".into(), EDGE_FILTER, false)]);
}

/// textPath の href は描き直さないので輪にしない（文書の 2 回目のレビュー）。tref は描かないので、href も塗りも辺にしない
/// （ADR-227 (8)）。
#[test]
fn text_hrefs_are_not_cycles() {
    let (edges, _, _, cycles) = run(r##"<g id="g"><text><textPath id="p" href="#g">x</textPath></text></g>"##);
    assert_eq!((edges, cycles), (vec![("p".into(), vec![("g".into(), EDGE_TEXT, false)])], 0));
    let (edges, _, _, cycles) =
        run(r##"<linearGradient id="l"/><text id="t">ab<tref id="r" xlink:href="#t" fill="url(#l)"/></text>"##);
    assert_eq!((edges, cycles), (vec![], 0));
}

/// 文字の中の要素の辺：字を持つ `a` は受け継いだ塗りを使い、tspan と `a` の効果は要素の辺になる。文字の外の `a` は塗らない
/// （B19・ADR-227 (8)）。
#[test]
fn text_content_edges() {
    let defs = r##"<linearGradient id="l"/><filter id="f"/><mask id="m"/><clipPath id="c"/><g id="k"/>"##;
    let (edges, ..) = run(&format!(
        r##"{defs}<a id="o" fill="url(#l)"><text id="t">x<a id="a" stroke="url(#l)" mask="url(#m)">y</a><tspan id="s"
            filter="url(#f)" clip-path="url(#c)">z<a id="d" stroke="url(#l)">w</a></tspan></text></a><use id="u" href="#t"/>"##
    ));
    let get = |id: &str| edges.iter().find(|e| e.0 == id).map(|e| e.1.clone()).unwrap_or_default();
    let has = |id: &str, to: &str, kind: u8| get(id).iter().any(|e| e.0 == to && e.1 == kind && !e.2);
    assert_eq!(get("o"), []);
    assert!(has("t", "l", EDGE_FILL));
    assert!(has("a", "l", EDGE_FILL) && has("a", "l", EDGE_STROKE) && has("a", "m", EDGE_MASK));
    assert!(has("d", "l", EDGE_FILL) && has("d", "l", EDGE_STROKE));
    assert!(has("s", "l", EDGE_FILL) && has("s", "f", EDGE_FILTER) && has("s", "c", EDGE_CLIP));
    // `text` の外の `tspan` の中の `a` は塗らない
    let (edges, ..) = run(r##"<linearGradient id="l"/><tspan><a fill="url(#l)">x</a></tspan>"##);
    assert_eq!(edges, []);
    // clipPath の中では塗りの辺を張らない
    let (edges, ..) = run(r##"<linearGradient id="l"/><clipPath><text><a fill="url(#l)">x</a></text></clipPath>"##);
    assert_eq!(edges, []);
}

/// 文字の節の数え：木に作りうる節は、文字の節の数 ＋ 中の要素の数 ＋ 1。塗りの参照先は文字の節ごとに数える。
#[test]
fn text_parts_count_nodes() {
    let shapes = |body: &str| {
        let svg = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\">{body}</svg>");
        crate::doc::parse(svg.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap().refs().weights.shapes
    };
    assert_eq!(shapes("<text>a</text>"), 2);
    assert_eq!(shapes("<text>a<tspan>b</tspan>c<a>d<!-- -->e</a></text>"), 4 + 1 + 2 + 1);
    assert_eq!(shapes("<text/><rect/>"), 2);
    // `text` の中の `text`（`use` で指せば描く）
    assert_eq!(shapes("<text>a<text>b</text></text>"), 4);
    // 文字の外の a・tspan の字は数えない
    assert_eq!(shapes("<a>a</a><rect/><text/>"), 2);
    let rects = "<rect/>".repeat(20);
    let count = |t: &str| run(&format!("<pattern id=\"P\">{rects}</pattern><text fill=\"url(#P)\">{t}</text>")).2;
    assert_eq!(count("a"), 3 + 21);
    assert_eq!(count("a<!-- -->b<!-- -->c"), 3 + 3 * 21);
}

/// marker の中の context-fill・context-stroke は、marker を付けた要素の塗りの参照先の中身を作るので、塗りの参照先は marker の
/// 中の塗る要素の数の倍で数える（入れ子にした展開の爆弾を estimate_build で断る。文書の 3 回目のレビュー）。
#[test]
fn context_paint_in_markers_multiplies() {
    let k = 4;
    let ctx: String = (0..k).map(|_| "<rect fill=\"context-fill\"/>").collect();
    let mut body = String::from("<defs><pattern id=\"p0\"><rect/></pattern>");
    for i in 1..=8 {
        body.push_str(&format!(
            "<marker id=\"m{i}\">{ctx}</marker><pattern id=\"p{i}\"><path d=\"M0 0L1 1L2 2\" fill=\"url(#p{})\" marker-start=\"url(#m{i})\" marker-end=\"url(#m{i})\"/></pattern>",
            i - 1
        ));
    }
    body.push_str("</defs><rect fill=\"url(#p8)\"/>");
    let (_, _, n, _) = run(&body);
    // 1 段ごとに (2K + 1) 倍
    assert!(n > 9u64.pow(7), "{n}");
}

/// 絵の見方の輪で取り除いた use の辺の先が、切り抜きの形としてはほかの道で届かないときも、その中身を数える（数え漏らすと、木を作る段が
/// 見積もりを超える）。
#[test]
fn removed_use_targets_are_counted_as_shapes() {
    let count = |k: usize| {
        let shapes = "<rect width=\"9\" height=\"9\"/>".repeat(k);
        run(&format!(
            "<pattern id=\"q\"><rect/></pattern><defs><g id=\"t\"><rect fill=\"url(#p)\"/>{shapes}</g></defs>\
             <clipPath id=\"c\"><g id=\"s\"><use href=\"#t\"/></g><rect id=\"z\" fill=\"url(#q)\"/></clipPath>\
             <pattern id=\"p\"><use href=\"#s\"/></pattern><use href=\"#z\"/><rect clip-path=\"url(#c)\"/>"
        ))
    };
    let (few, many) = (count(0), count(50));
    assert!(few.3 > 0);
    // 形としての数（塗りの pattern の中身を含む、絵としての数ではない）
    assert_eq!((few.2, many.2), (16, 66));
}

/// 切り抜きの形としてだけ届く use の中身でも、use から `inherit` で受け取る参照を、受け取る要素の数だけ数える。
#[test]
fn shape_use_contents_inherit_lists() {
    let count = |fill: &str, k: usize| {
        let kids = "<rect style=\"clip-path:inherit\"/>".repeat(k);
        run(&format!(
            "<pattern id=\"q\"><rect/></pattern><clipPath id=\"k\"><rect/><rect/><rect/></clipPath><defs><g id=\"t\" style=\"clip-path:inherit\">{kids}</g></defs>\
             <clipPath id=\"c\"><use href=\"#t\" clip-path=\"url(#k)\"/><rect id=\"z\" fill=\"{fill}\"/></clipPath>\
             <use href=\"#z\"/><rect clip-path=\"url(#c)\"/>"
        ))
        .2
    };
    // 塗りの辺があると見方を分ける：足した pattern の分だけ増え、ほかの数は分けない文書と同じ
    let plain = [count("red", 0), count("red", 10)];
    let split = [count("url(#q)", 0), count("url(#q)", 10)];
    assert!(plain[1] >= plain[0] + 40, "{plain:?}");
    assert_eq!(split.map(|x| x - (split[0] - plain[0])), plain);
}

/// 切り抜きの形だけに使う図形（描かない `use` が指していても）の塗りの pattern と mask は数えに届かないので、型紙の印も付けない
/// （付けると、見積もりに入らない型紙を作る）。形を切る clipPath には付ける。
#[test]
fn shape_paints_and_masks_want_no_templates() {
    let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"9\" height=\"9\">\
        <pattern id=\"q\"><rect/></pattern><pattern id=\"p\"><rect/></pattern><clipPath id=\"s\"><rect/></clipPath><mask id=\"m\"><rect/></mask>\
        <clipPath><rect id=\"z\" fill=\"url(#q)\"/></clipPath><use href=\"#z\"/>\
        <clipPath id=\"c\"><rect id=\"r\" fill=\"url(#p)\" clip-path=\"url(#s)\" mask=\"url(#m)\"/></clipPath><defs><use href=\"#r\"/></defs><rect clip-path=\"url(#c)\"/></svg>";
    let d = crate::doc::parse(svg.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
    let b = Budget::new(crate::error::Stage::Parse, u64::MAX, u64::MAX, &Never);
    let want = |id: &[u8]| {
        let nodes = d.xml().nodes.as_slice();
        let i = nodes.iter().position(|n| d.xml().attr(svg.as_bytes(), n, NS_NONE, b"id", &b).unwrap() == Some(id));
        d.refs().wants.as_slice().get(i.unwrap()).copied().unwrap() != 0
    };
    assert_eq!([b"q", b"p", b"m", b"s", b"c"].map(|id| want(id)), [true, false, false, true, true]);
}

/// 種つきの xorshift（試験の入力を作るだけ）。
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// 参照の多い乱数の文書。
fn random_doc(r: &mut Rng, size: usize) -> String {
    let names = ["g", "rect", "use", "pattern", "mask", "filter", "clipPath", "marker", "path", "symbol"];
    let mut s = String::from("<svg xmlns=\"http://www.w3.org/2000/svg\">");
    let mut open: Vec<&str> = Vec::new();
    for i in 0..size {
        if r.below(4) == 0
            && let Some(t) = open.pop()
        {
            s.push_str(&format!("</{t}>"));
            continue;
        }
        let name = names[r.below(names.len() as u64) as usize];
        let target = |r: &mut Rng| format!("#e{}", r.below(size as u64));
        let mut attrs = format!(" id=\"e{i}\"");
        match r.below(6) {
            0 => attrs.push_str(&format!(" href=\"{}\"", target(r))),
            1 => attrs.push_str(&format!(" fill=\"url({})\"", target(r))),
            2 => attrs.push_str(&format!(" mask=\"url({})\"", target(r))),
            3 => attrs.push_str(&format!(" filter=\"url({}) url({})\"", target(r), target(r))),
            4 => attrs.push_str(&format!(" clip-path=\"url({})\" marker-end=\"url({})\"", target(r), target(r))),
            _ => {}
        }
        if r.below(2) == 0 {
            s.push_str(&format!("<{name}{attrs}/>"));
        } else {
            s.push_str(&format!("<{name}{attrs}>"));
            open.push(name);
        }
    }
    while let Some(t) = open.pop() {
        s.push_str(&format!("</{t}>"));
    }
    s.push_str("</svg>");
    s
}

/// 輪を取り除いたあとの図に輪がなく、取り除いた辺はどれももとの図の輪の上にある（乱数の文書 3,000 件と、mask を clipPath と線に替えた
/// 2,000 件。文書の 3 回目のレビュー）。clipPath の中の塗りの辺を持つ文書では、節を絵（番号そのまま）と形（番号 ＋ 節の数）に
/// 分けた図で見る：clipPath から子へは形、形の子と use の中身も形、clip-path と marker の先は絵で、形の塗り・線・filter・mask は使わない。
/// 取り除いた辺は、この図か、clipPath の中の塗りの辺を足す前の図（見方を分けない）の輪の上にある。
#[test]
fn removed_edges_are_on_cycles_and_leave_no_cycle() {
    let mut r = Rng(0x0c0f_fee5_1234_5678);
    let mut removed_total = 0usize;
    let mut split_total = 0usize;
    for case in 0..5_000 {
        let size = 5 + r.below(40) as usize;
        let mut svg = random_doc(&mut r, size);
        if case >= 3_000 {
            svg = svg.replace(" mask=", " stroke=").replace("<mask", "<clipPath").replace("</mask", "</clipPath");
        }
        let d = crate::doc::parse(svg.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
        let doc = d.xml();
        let refs = d.refs();
        let total = refs.start.len() - 1;
        let clip = |i: usize| doc.nodes.as_slice().get(i).is_some_and(|n| n.local.of(svg.as_bytes()) == b"clipPath");
        let in_clip = |i: usize| {
            let mut x = doc.nodes.as_slice().get(i).map_or(NONE, |n| n.parent);
            while x != NONE && !clip(x as usize) {
                x = doc.node(x).unwrap().parent;
            }
            x != NONE
        };
        let paint = |kind: u8| matches!(kind, EDGE_FILL | EDGE_STROKE);
        let split = (0..total).any(|i| refs.of(i as u32).iter().any(|e| paint(e.kind)) && in_clip(i));
        split_total += usize::from(split);
        let states = if split { total * 2 } else { total };
        // 図（子の辺と、文字の辺を除く参照の辺）。`all` は取り除く前の図
        let mut live: Vec<Vec<usize>> = vec![Vec::new(); states];
        let mut all: Vec<Vec<usize>> = vec![Vec::new(); states];
        for s in 0..states {
            let Some(n) = doc.nodes.as_slice().get(s % total) else { continue };
            let mut c = n.first_child;
            while c != NONE {
                let x = doc.node(c).unwrap();
                if x.kind == KIND_ELEMENT {
                    let to = c as usize + if split && (s >= total || clip(s)) { total } else { 0 };
                    live[s].push(to);
                    all[s].push(to);
                }
                c = x.next_sibling;
            }
        }
        // 文書の節 `i` から `t` への辺の、図の中の辺
        let arcs = |i: usize, t: usize, kind: u8| {
            let mut arcs = vec![(i, t)];
            if split && !paint(kind) && !matches!(kind, EDGE_FILTER | EDGE_MASK) {
                arcs.push((i + total, t + if kind == EDGE_USE { total } else { 0 }));
            }
            arcs
        };
        let mut removed: Vec<(usize, usize, u8)> = Vec::new();
        // 塗りの辺を足す前の図（見方を分けない）
        let mut whole: Vec<Vec<usize>> = (0..total).map(|i| all[i].iter().map(|&t| t % total).collect()).collect();
        // 自分の要素の子を持つ pattern の href は属性だけを受け継ぐので図に入れない（ADR-150）
        let attrs_only = |i: usize, kind: u8| {
            let n = &doc.nodes.as_slice()[i];
            let mut c = n.first_child;
            let mut has = false;
            while c != NONE {
                let x = doc.node(c).unwrap();
                has |= x.kind == KIND_ELEMENT;
                c = x.next_sibling;
            }
            kind == EDGE_USE && n.kind == KIND_ELEMENT && n.local.of(svg.as_bytes()) == b"pattern" && has
        };
        for (i, before) in whole.iter_mut().enumerate() {
            for e in refs.of(i as u32) {
                if e.kind == EDGE_TEXT || (i < doc.nodes.len() && attrs_only(i, e.kind)) {
                    continue;
                }
                if !(paint(e.kind) && in_clip(i)) {
                    before.push(e.target as usize);
                }
                for (u, v) in arcs(i, e.target as usize, e.kind) {
                    all[u].push(v);
                    if e.removed == 0 {
                        live[u].push(v);
                    }
                }
                if e.removed != 0 {
                    removed.push((i, e.target as usize, e.kind));
                }
            }
        }
        removed_total += removed.len();
        // 残りの図に輪がない（入りの数で並べきれる）
        let mut indeg = vec![0usize; states];
        for adj in &live {
            for &t in adj {
                indeg[t] += 1;
            }
        }
        let mut queue: Vec<usize> = (0..states).filter(|&i| indeg[i] == 0).collect();
        let mut seen = 0usize;
        while let Some(v) = queue.pop() {
            seen += 1;
            for &t in &live[v] {
                indeg[t] -= 1;
                if indeg[t] == 0 {
                    queue.push(t);
                }
            }
        }
        assert_eq!(seen, states, "{case} 件目：輪が残る\n{svg}");
        // 取り除いた辺 u → v は、もとの図で v から u に届く（どちらかの見方か、足す前の図で、輪の上にある）
        let reaches = |graph: &[Vec<usize>], v: usize, u: usize| {
            let mut mark = vec![false; graph.len()];
            let mut st = vec![v];
            mark[v] = true;
            while let Some(x) = st.pop() {
                for &y in &graph[x] {
                    if !mark[y] {
                        mark[y] = true;
                        st.push(y);
                    }
                }
            }
            mark[u]
        };
        for &e in &removed {
            let before = !(paint(e.2) && in_clip(e.0)) && reaches(&whole, e.1, e.0);
            let on_cycle = before || arcs(e.0, e.1, e.2).iter().any(|&(u, v)| reaches(&all, v, u));
            assert!(on_cycle, "{case} 件目：輪でない辺 {e:?} を取り除いた\n{svg}");
        }
        // 警告の数は取り除いた辺の数
        let warns = d.report().warnings().filter(|w| w.kind == crate::report::WarningKind::ReferenceCycle).count();
        assert_eq!(warns, removed.len(), "{case} 件目\n{svg}");
    }
    // filter の href を辺にしない（M4 の単位 B。Chrome と同じ）ので、取り除く辺は 975（前は 1,000 を超えた）
    assert!(removed_total > 900, "{removed_total}");
    assert!(split_total > 100, "{split_total}");
}

/// clipPath の中の塗りの辺を足して見方を分けても、ほかの所の輪の切り方は変わらない（乱数の文書の末に、関係のない「切り抜きの形を
/// 絵としても描く」図形を足して、取り除いた辺を比べる）。
#[test]
fn split_views_keep_other_removals() {
    let mut r = Rng(0x5eed_0f1e_2d3c_4b5a);
    let mut removed_total = 0usize;
    for case in 0..3_000 {
        let size = 5 + r.below(40) as usize;
        let mut svg = random_doc(&mut r, size);
        // 中の塗りをなくして clipPath を増やす（見方を分けない文書にする）
        svg = svg.replace("<mask", "<clipPath").replace("</mask", "</clipPath").replace(" mask=", " clip-path=");
        svg = svg.replace(" fill=", " filter=").replace(" stroke=", " mask=");
        let more = svg.replace(
            "</svg>",
            "<clipPath><rect id=\"zz\" fill=\"url(#qq)\"/></clipPath><pattern id=\"qq\"/><use href=\"#zz\"/></svg>",
        );
        let removed = |svg: &str| {
            let d = crate::doc::parse(svg.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
            let refs = d.refs();
            let mut out: Vec<(usize, u8, usize)> = Vec::new();
            for i in 0..d.xml().nodes.len() {
                out.extend(
                    refs.of(i as u32).iter().enumerate().filter(|(_, e)| e.removed != 0).map(|(k, e)| (i, e.kind, k)),
                );
            }
            let paints = (0..d.xml().nodes.len()).any(|i| refs.of(i as u32).iter().any(|e| e.kind == EDGE_FILL));
            (out, paints)
        };
        let ((a, no), (b, yes)) = (removed(&svg), removed(&more));
        assert!(!no && yes);
        assert_eq!(a, b, "{case} 件目\n{svg}");
        removed_total += a.len();
    }
    assert!(removed_total > 500, "{removed_total}");
}

/// 輪の鎖（pattern X の中の mask の鎖が X を塗る）でも 1 度の歩きで取り除き、手間が鎖の長さに比例する（文書の 3 回目の
/// レビュー：取り残しの歩きは輪ごとに歩き直していた）。
#[test]
fn chained_cycles_in_one_walk() {
    let work = |k: usize| {
        let masks: String = (1..=k)
            .map(|i| format!("<mask id=\"Y{i}\"><rect fill=\"url(#X)\" mask=\"url(#Y{})\"/></mask>", i - 1))
            .collect();
        let svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\"><pattern id=\"X\"><mask id=\"Y0\"><rect/></mask>{masks}</pattern><rect mask=\"url(#Y{k})\"/></svg>"
        );
        crate::doc::estimate_parse(svg.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap().work
    };
    let (a, b) = (work(1_000), work(2_000));
    assert!(b < a * 3, "{a} → {b}");
}

/// use の中身の clip-path・mask・filter の inherit は use の値を受け取るので、use の並びの参照先はその要素の数の分も実体に
/// なる（数え漏らすと入れ子の展開の爆弾が estimate_build を抜ける。文書の 4 回目のレビュー）。
#[test]
fn use_content_inherit_multiplies_lists() {
    let rects: String = (0..10).map(|_| "<rect style=\"mask:inherit\"/>").collect();
    let mut body = format!("<defs><mask id=\"k0\"><rect/></mask><g id=\"c\" style=\"mask:inherit\">{rects}</g>");
    for i in 1..=8 {
        body.push_str(&format!("<mask id=\"k{i}\"><use href=\"#c\" mask=\"url(#k{})\"/></mask>", i - 1));
    }
    body.push_str("</defs><rect mask=\"url(#k8)\"/>");
    let (_, _, n, cycles) = run(&body);
    assert_eq!(cycles, 0);
    // 1 段ごとにおよそ 12 倍
    assert!(n > 10u64.pow(8), "{n}");
}

/// 受け継ぐ参照の規則の値は値ごとに 1 度だけ引き、読まなかった参照も 1 度だけ載せる（文書の 4 回目のレビュー）。
#[test]
fn inherited_sheet_values_resolve_once() {
    let long = "a".repeat(20_000);
    let svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\"><style>path{{marker:url(x.svg#{long})}}</style>{}</svg>",
        "<path d=\"M0 0L1 1\"/>".repeat(2_000)
    );
    let e = crate::doc::estimate_parse(svg.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
    assert!(e.result_bytes < 4 << 20, "{}", e.result_bytes);
    let d = crate::doc::parse(svg.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
    assert_eq!(d.report().unread_refs().count(), 1);
}

/// use から受け継いだ marker の中の `context-fill` は、中身の要素が自分で持つ塗りを使うので、その参照先も marker の中の
/// 塗る要素の数だけ実体になる（入れ子の use を挟んでも同じ。文書の 5 回目のレビュー）。
#[test]
fn use_marker_context_fill_uses_content_paint() {
    let rects = "<rect/>".repeat(20);
    let ctx = "<rect fill=\"context-fill\"/>".repeat(10);
    let defs = format!(
        "<defs><pattern id=\"P\">{rects}</pattern><marker id=\"M\">{ctx}</marker><g id=\"G\"><path d=\"M0 0L1 1\" fill=\"url(#P)\"/></g>\
         <g id=\"H\"><use href=\"#I\" fill=\"url(#P)\"/></g><g id=\"I\"><path d=\"M0 0L1 1\"/></g></defs>"
    );
    // 中身の path が自分で P を持つ：use 3 つ × marker の塗る要素 10 × P の 21
    let (_, _, n, _) = run(&format!("{defs}{}", "<use href=\"#G\" marker-end=\"url(#M)\"/>".repeat(3)));
    assert!(n >= 3 * 10 * 21, "{n}");
    // 塗りが中の use から来る：同じ数
    let (_, _, n, _) = run(&format!("{defs}{}", "<use href=\"#H\" marker-end=\"url(#M)\"/>".repeat(3)));
    assert!(n >= 3 * 10 * 21, "{n}");
}

/// text・tspan の塗りの参照先は、塗る要素ごとに 1 度（子の tspan は自分の辺で数えるので、親の倍率に入れない。入れ子で
/// 2 乗に数えすぎていた。文書の 5 回目のレビュー）。
#[test]
fn nested_tspans_count_each_paint_once() {
    let rects = "<rect/>".repeat(20);
    let open = "<tspan>".repeat(10);
    let close = "</tspan>".repeat(10);
    let (_, _, n, _) = run(&format!("<pattern id=\"P\">{rects}</pattern><text fill=\"url(#P)\">{open}a{close}</text>"));
    // 根・pattern・text と tspan 10・塗る要素 11 × P の 21
    assert_eq!(n, 1 + 1 + 11 + 11 * 21);
}

/// 輪として取り除いた辺の先は、M2 が 1 段だけ描き直すので、その中身も展開の数に入れる（use の文脈では輪でない形。
/// Chrome と resvg は描く。ADR-86 (1)）。
#[test]
fn removed_cycle_edges_count_one_level() {
    let rects = "<rect/>".repeat(100);
    let (_, _, n, cycles) =
        run(&format!("<pattern id=\"p\"><use href=\"#r\"/>{rects}</pattern><g fill=\"url(#p)\"><rect id=\"r\"/></g>"));
    assert!(cycles > 0);
    assert!(n >= 100, "{n}");
    // 本当の輪（use が自分を含む g を指す）は足さない（M2 も描かない。文書の 6 回目のレビュー）：根・g・use・rect 100
    let (_, _, n, cycles) = run(&format!("<g id=\"g\"><use href=\"#g\"/>{rects}</g>"));
    assert!(cycles > 0);
    assert_eq!(n, 3 + 100);
}

/// 本当の輪（取り除いた辺の行き先が自分か祖先で、その間に参照で入る節がない）は、2 度目の数えで先を足さない。足すと
/// 「中の要素の数 × 参照の数」に数えすぎ、resvg が描く文書を断っていた（文書の 6 回目のレビュー。ADR-87 (1)）。
#[test]
fn true_cycles_are_not_counted_twice() {
    // marker の中の path にも規則で marker が付く：根・style・marker と、矢印ごとに path 1 ＋ marker 1 ＋ 中の path 20
    let inner = "<path d=\"M0 0L1 1\"/>".repeat(20);
    let arrows = "<path d=\"M0 0L1 1\"/>".repeat(100);
    let (_, _, n, cycles) =
        run(&format!("<style>path{{marker-end:url(#m)}}</style><marker id=\"m\">{inner}</marker>{arrows}"));
    assert!(cycles > 0);
    assert_eq!(n, 3 + 100 * 22);
    // pattern の中の rect にも規則で同じ pattern の塗り：rect ごとに 1 ＋ pattern 1 ＋ 中の rect 10
    let inner = "<rect/>".repeat(10);
    let rects = "<rect/>".repeat(100);
    let (_, _, n, cycles) =
        run(&format!("<style>rect{{fill:url(#p)}}</style><pattern id=\"p\">{inner}</pattern>{rects}"));
    assert!(cycles > 0);
    assert_eq!(n, 3 + 100 * 12);
    // mask も同じ
    let (_, _, n, _) = run(&format!("<style>rect{{mask:url(#k)}}</style><mask id=\"k\">{inner}</mask>{rects}"));
    assert_eq!(n, 3 + 100 * 12);
    // 自分を含む g を指す use が 15：根・g・use 15
    let uses = "<use href=\"#g\"/>".repeat(15);
    let (_, _, n, _) = run(&format!("<g id=\"g\">{uses}</g>"));
    assert_eq!(n, 2 + 15);
    // 間の節が参照で入るなら輪でない実体があるので足す：use が中の g を指すと、その中の rect は p の中身でない
    let (_, _, n, _) =
        run(&format!("<pattern id=\"p\"><g id=\"q\"><rect fill=\"url(#p)\"/></g>{inner}</pattern><use href=\"#q\"/>"));
    assert!(n >= 2 + 1 + 2 + 12, "{n}");
}

/// marker は図形のすべてに付く（SVG 2・resvg と同じ。rect・circle・ellipse も数える。ADR-87 (3)）。
#[test]
fn markers_on_all_shapes() {
    let inner = "<rect/>".repeat(10);
    for shape in
        ["<rect marker-end=\"url(#m)\"/>", "<circle marker-end=\"url(#m)\"/>", "<ellipse marker-end=\"url(#m)\"/>"]
    {
        let (_, _, n, _) = run(&format!("<marker id=\"m\">{inner}</marker>{}", shape.repeat(5)));
        // 根・marker と、図形ごとに 1 ＋ marker 1 ＋ 中の rect 10
        assert_eq!(n, 2 + 5 * 12, "{shape}");
    }
    // 文字には付かない
    let (_, _, n, _) = run(&format!("<marker id=\"m\">{inner}</marker><text marker-end=\"url(#m)\">a</text>"));
    assert_eq!(n, 3);
}
