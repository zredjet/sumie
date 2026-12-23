#![allow(clippy::disallowed_macros, clippy::disallowed_methods)]

use super::*;
use crate::cancel::Never;
use crate::style::ParseOptions;

fn needs_of(body: &str) -> Needs {
    let svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" width=\"10\" height=\"10\">{body}</svg>"
    );
    crate::doc::parse(svg.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap().needs()
}

const PNG: &str = "data:image/png;base64,AAAA";

#[test]
fn images_on_the_drawn_paths() {
    let raster = |b: &str| needs_of(b).raster_images;
    assert!(raster(&format!("<image href=\"{PNG}\"/>")));
    assert!(raster("<image xlink:href=\"a.jpg\"/>"));
    // 参照されない defs・display: none・選ばれない switch・条件が偽・clipPath の中は数えない
    assert!(!raster(&format!("<defs><image href=\"{PNG}\"/></defs>")));
    assert!(!raster(&format!("<g display=\"none\"><image href=\"{PNG}\"/></g>")));
    assert!(!raster(&format!("<g style=\"display: none\"><image href=\"{PNG}\"/></g>")));
    assert!(!raster(&format!("<switch><rect/><image href=\"{PNG}\"/></switch>")));
    assert!(!raster(&format!("<image systemLanguage=\"xx\" href=\"{PNG}\"/>")));
    assert!(!raster(&format!("<clipPath id=\"c\"><image href=\"{PNG}\"/></clipPath><rect clip-path=\"url(#c)\"/>")));
    assert!(!raster(&format!("<bogus><image href=\"{PNG}\"/></bogus>")));
    // 参照の辺で入った入れ物の中は数える
    assert!(raster(&format!("<defs><image id=\"i\" href=\"{PNG}\"/></defs><use href=\"#i\"/>")));
    assert!(raster(&format!("<pattern id=\"p\"><image href=\"{PNG}\"/></pattern><rect fill=\"url(#p)\"/>")));
    assert!(raster(&format!("<mask id=\"m\"><image href=\"{PNG}\"/></mask><rect mask=\"url(#m)\"/>")));
    assert!(raster(&format!("<filter id=\"f\"><feImage href=\"{PNG}\"/></filter><rect filter=\"url(#f)\"/>")));
    // SVG の画像
    let n = needs_of("<image href=\"data:image/svg+xml;utf8,&lt;svg/&gt;\"/><image href=\"b.SVG?x=1\"/>");
    assert!(n.svg_images && !n.raster_images);
    // 文字は要素の有無
    assert!(needs_of("<defs><text>a</text></defs>").text);
    assert!(!needs_of("<rect/>").text);
}

/// 描かない入れ物が参照より前に子の辺で来ても、参照の辺で来たら中をたどる。switch が選ばない子・条件が偽の祖先の中の
/// 要素も、参照の辺で入れば描く（Chrome・usvg と同じ。文書の 1 回目のレビュー）。
#[test]
fn referenced_images_regardless_of_order_and_context() {
    let raster = |b: &str| needs_of(b).raster_images;
    let img = format!("<image href=\"{PNG}\"/>");
    for doc in [
        format!("<rect fill=\"url(#p)\"/><pattern id=\"p\">{img}</pattern>"),
        format!("<pattern id=\"p\">{img}</pattern><rect fill=\"url(#p)\"/>"),
        format!("<use href=\"#s\"/><symbol id=\"s\">{img}</symbol>"),
        format!("<rect filter=\"url(#f)\"/><filter id=\"f\"><feImage href=\"{PNG}\"/></filter>"),
        format!("<rect mask=\"url(#m)\"/><mask id=\"m\">{img}</mask>"),
        format!("<path d=\"M0 0L1 1\" marker-end=\"url(#k)\"/><marker id=\"k\">{img}</marker>"),
        format!("<switch><rect/><image id=\"b\" href=\"{PNG}\"/></switch><use href=\"#b\"/>"),
        format!("<g systemLanguage=\"xx\"><image id=\"c\" href=\"{PNG}\"/></g><use href=\"#c\"/>"),
    ] {
        assert!(raster(&doc), "{doc}");
    }
    // 自分の条件が偽なら参照しても描かない。図形・文字の中の画像は描かない
    for doc in [
        format!("<image id=\"d\" systemLanguage=\"xx\" href=\"{PNG}\"/><use href=\"#d\"/>"),
        format!("<rect>{img}</rect>"),
        format!("<text>{img}</text>"),
        format!("<g style=\"display: n\\6f ne\">{img}</g>"),
    ] {
        assert!(!raster(&doc), "{doc}");
    }
}

/// 参照の辺で入った描かない入れ物には display と自分の条件が効かない（SVG 1.1・2・resvg。文書の 2 回目のレビュー）。
/// 結果は文書の順に依らず、filter の中の fe… でない要素と、根が svg でない文書の画像は数えない。
#[test]
fn referenced_containers_ignore_display_and_conditions() {
    let raster = |b: &str| needs_of(b).raster_images;
    let img = format!("<image href=\"{PNG}\"/>");
    for attr in ["display=\"none\"", "style=\"display:none\"", "systemLanguage=\"xx\"", "requiredExtensions=\"\""] {
        for doc in [
            format!("<pattern id=\"p\" {attr}>{img}</pattern><rect fill=\"url(#p)\"/>"),
            format!("<marker id=\"k\" {attr}>{img}</marker><path d=\"M0 0L1 1\" marker-end=\"url(#k)\"/>"),
            format!("<mask id=\"m\" {attr}>{img}</mask><rect mask=\"url(#m)\"/>"),
            format!("<symbol id=\"s\" {attr}>{img}</symbol><use href=\"#s\"/>"),
            format!("<filter id=\"f\" {attr}><feImage href=\"{PNG}\"/></filter><rect filter=\"url(#f)\"/>"),
        ] {
            assert!(raster(&doc), "{doc}");
        }
    }
    // 文書の順に依らない（use から文字の中の a を参照する）
    let a = needs_of(&format!("<use href=\"#a\"/><text><a id=\"a\">{img}</a></text>")).raster_images;
    let b = needs_of(&format!("<text><a id=\"a\">{img}</a></text><use href=\"#a\"/>")).raster_images;
    assert_eq!(a, b);
    // filter の中に直に置いた image は描かない
    assert!(!raster(&format!("<filter id=\"f\">{img}</filter><rect filter=\"url(#f)\"/>")));
    let svg = format!("<g xmlns=\"http://www.w3.org/2000/svg\">{img}</g>");
    let d = crate::doc::parse(svg.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
    assert!(!d.needs().raster_images);
}

/// 輪として取り除いた参照の先（use の文脈では輪でないもの）も、M2 が 1 段だけ描き直すので要るものに入れる（ADR-86 (1)）。
#[test]
fn removed_cycle_edges_are_followed() {
    let n = needs_of(&format!(
        "<pattern id=\"p\"><use href=\"#r\"/><image href=\"{PNG}\"/></pattern><g fill=\"url(#p)\"><rect id=\"r\"/></g>"
    ));
    assert!(n.raster_images);
}

/// use の中身の影の木で display・content-visibility の当たり方が変われば、どこかの文脈で描く画像を数える（ADR-114 (8)）。
#[test]
fn shadow_tree_display_counts_images() {
    let raster = |b: &str| needs_of(b).raster_images;
    // 文書の中では `g > image` が当たって隠れるが、use の中身の参照先（影の根の子）には当たらない
    assert!(raster(&format!(
        "<style>g > image{{display:none}}</style><defs><g><image id=\"i\" href=\"{PNG}\"/></g></defs><use href=\"#i\"/>"
    )));
    assert!(raster(&format!(
        "<style>defs > g{{content-visibility:hidden}}</style><defs><g id=\"g\"><image href=\"{PNG}\"/></g></defs>\
         <use href=\"#g\"/>"
    )));
    // どの文脈でも隠れれば数えない
    assert!(!raster(&format!(
        "<style>g > image, image:first-child{{display:none}}</style><defs><g><image id=\"i\" href=\"{PNG}\"/></g></defs>\
         <use href=\"#i\"/>"
    )));
}

/// display: contents の g・use の content-visibility: hidden は中身を隠さない（walk と同じ。単位 B の 1 回目のレビュー）。
#[test]
fn display_contents_ignores_content_visibility() {
    let raster = |b: &str| needs_of(b).raster_images;
    assert!(raster(&format!("<g style=\"display:contents;content-visibility:hidden\"><image href=\"{PNG}\"/></g>")));
    assert!(!raster(&format!("<g style=\"content-visibility:hidden\"><image href=\"{PNG}\"/></g>")));
}

/// display: inherit で contents を受け継ぎうる g の content-visibility: hidden は中身を隠さない（安全側。単位 B の 2 回目の
/// レビュー）。
#[test]
fn inherited_display_contents_keeps_images() {
    let raster = |b: &str| needs_of(b).raster_images;
    assert!(raster(&format!(
        "<g style=\"display:contents\"><g style=\"display:inherit;content-visibility:hidden\"><image href=\"{PNG}\"/></g></g>"
    )));
}

/// 条件の偽の display: contents の g の中の画像も数える（Chrome は条件を見ずに子を描く。単位 B の 3 回目のレビュー）。
#[test]
fn contents_conditions_keep_images() {
    let raster = |b: &str| needs_of(b).raster_images;
    assert!(raster(&format!("<g style=\"display:contents\" systemLanguage=\"zz\"><image href=\"{PNG}\"/></g>")));
    assert!(!raster(&format!("<g systemLanguage=\"zz\"><image href=\"{PNG}\"/></g>")));
    // 文字の中の `tspan` も同じ
    let text = |style: &str| {
        raster(&format!(
            "<pattern id=\"p\"><image href=\"{PNG}\"/></pattern><text>a<tspan style=\"{style}\" systemLanguage=\"zz\">\
             <tspan fill=\"url(#p)\">b</tspan></tspan></text>"
        ))
    };
    assert!(text("display:contents") && !text(""));
}

/// M4 の単位 C3：feImage の data: の画像は、描く要素の filter の並びが指す filter の直下のものだけを数えて一覧に入れる。
/// feImage 自身の display・条件は効かない（Chrome と同じ）。use で指した filter・filter の直下でない feImage（とその辺）は
/// 数えない。文書の順に依らない（filter の並びの辺と参照の辺の印を分ける）。規則の並びと `inherit` で指す filter も数える。
#[test]
fn feimage_images_follow_filter_lists() {
    let listed = |b: &str| {
        let svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" width=\"10\" height=\"10\">{b}</svg>"
        );
        let d = crate::doc::parse(svg.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
        (d.images.len(), d.needs().raster_images)
    };
    let f = format!("<filter id=\"f\"><feImage id=\"fe\" href=\"{PNG}\"/></filter>");
    let used = "<rect filter=\"url(#f)\"/>";
    for doc in [
        format!("{f}{used}"),
        format!("{used}{f}"),
        // use で指した filter と、filter の並びで指した filter（どちらの順でも）
        format!("<use href=\"#f\"/>{f}{used}"),
        format!("{used}{f}<use href=\"#f\"/>"),
        // use で指した feImage と、filter の直下の feImage（どちらの順でも）
        format!("<use href=\"#fe\"/>{f}{used}"),
        format!("{used}{f}<use href=\"#fe\"/>"),
        // feImage 自身の display・条件は効かない
        format!("<filter id=\"f\"><feImage display=\"none\" href=\"{PNG}\"/></filter>{used}"),
        format!("<filter id=\"f\"><feImage style=\"display:none\" href=\"{PNG}\"/></filter>{used}"),
        format!("<filter id=\"f\"><feImage systemLanguage=\"zz\" href=\"{PNG}\"/></filter>{used}"),
        format!("<filter id=\"f\"><feImage requiredExtensions=\"x\" href=\"{PNG}\"/></filter>{used}"),
        // 規則の並び（要素の間で共有する並びの節）と、`filter: inherit`
        format!("<style>.a {{ filter: url(#f) }}</style>{f}<rect class=\"a\"/><rect class=\"a\"/>"),
        format!("{f}<g filter=\"url(#f)\"><rect style=\"filter: inherit\"/></g>"),
    ] {
        assert_eq!(listed(&doc), (1, true), "{doc}");
    }
    // 要素の参照の先（display: none の feImage でも）の画像は数える
    let t = format!("<defs><g id=\"t\"><image href=\"{PNG}\"/></g></defs>");
    assert_eq!(
        listed(&format!("{t}<filter id=\"f\"><feImage display=\"none\" href=\"#t\"/></filter>{used}")),
        (1, true)
    );
    // 描かない道：use で指した filter・filter の直下でない feImage（参照先・塗りの辺も）・filter の中の feImage でない要素
    for doc in [
        format!("{f}<use href=\"#f\"/>"),
        format!("{f}<use href=\"#fe\"/>"),
        format!("{t}<filter id=\"f\"><feImage id=\"fe\" href=\"#t\"/></filter><use href=\"#fe\"/>"),
        format!(
            "<pattern id=\"p\"><image href=\"{PNG}\"/></pattern><filter id=\"f\"><feImage id=\"fe\" fill=\"url(#p)\"/></filter><use href=\"#fe\"/>"
        ),
        format!("<filter id=\"f\"><g><feImage href=\"{PNG}\"/></g></filter>{used}"),
    ] {
        assert_eq!(listed(&doc), (0, false), "{doc}");
    }
}
