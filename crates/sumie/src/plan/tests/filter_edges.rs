//! filter の箱と数を画素に直す決め（M4 の共有の直し）を、Chrome 159 の出力と照らす。

use super::filter_image::check;

mod data;

/// 領域・部分領域・タイルの折り返す矩形の辺が、整数から .001 画素までずれていても、その整数とみる（`EDGE_SLACK`）：.0009 は整数、
/// .0011 は次の画素。拡大・反転・objectBoundingBox の単位の下でも、画素にしたあとのずれで決まる。
#[test]
fn edges_near_integers_match_chrome() {
    let bad = check(data::SLACK);
    assert!(bad.is_empty(), "{bad:#?}");
    assert_eq!(data::SLACK.len(), 27);
    assert!(data::SLACK.iter().all(|c| c.4 == 0));
}
