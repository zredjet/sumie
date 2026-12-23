//! filter の箱と数を画素に直す決め（M4 の共有の直し）を、Chrome 159 の出力と照らす。

use super::filter_image::check;

mod data;

/// 領域・部分領域・タイルの折り返す矩形の辺が、整数から .001 画素までずれていても、その整数とみる（`EDGE_SLACK`）：.0009 は整数、
/// .0011 は次の画素。拡大・反転・objectBoundingBox の単位の下でも、画素にしたあとのずれで決まる。feConvolveMatrix の端の矩形
/// （部分領域と領域のどちらの側でも。端の色が両端で違う縞を折り返して読む）・`data:` の画像の部分領域（`raster`）と、部分領域より
/// 狭い領域も同じ。核の和の丸めで ±1 が 2 つに出る。
#[test]
fn edges_near_integers_match_chrome() {
    let bad = check(data::SLACK);
    assert!(bad.is_empty(), "{bad:#?}");
    assert_eq!(data::SLACK.len(), 32);
    let near: Vec<&str> = data::SLACK.iter().filter(|c| c.4 != 0).map(|c| c.0).collect();
    assert_eq!(near, ["conv-region", "conv-sub"]);
    assert!(data::SLACK.iter().all(|c| c.4 <= 1));
}

/// feOffset のずらし（値 × 単位 × 倍率）は、f32 に丸めてから整数へ丸める：.33333333 × 1.5 は .5 とみて 1 画素動く。ちょうど .5 と、
/// f32 でも .5 にならない値の向きは変わらない（縦は `rows-*`：境が、見る行に乗る縞）。リサンプルの縁（±1）が 2 つに出る。
#[test]
fn offsets_near_halves_match_chrome() {
    let bad = check(data::TIE);
    assert!(bad.is_empty(), "{bad:#?}");
    assert_eq!(data::TIE.len(), 18);
    let near: Vec<&str> = data::TIE.iter().filter(|c| c.4 != 0).map(|c| c.0).collect();
    assert_eq!(near, ["exact-scaled", "digits"]);
    assert!(data::TIE.iter().all(|c| c.4 <= 1));
}

/// 部分領域が filter の領域とユーザー単位で交わらない（触れるだけも）プリミティブは、同じ画素に掛かっていても何も出さない：塗るもの
/// （feFlood・feTurbulence・照明・偏りのある feConvolveMatrix）も、中身を読むものも、上下左右のどちらへ離れていても。右と下の辺は
/// f32 の「x + 幅」で、2⁻²⁰ までの重なりは重ならない（`sum-*`：書いた数の上では触れるだけの辺が重なる・重ならない・ちょうど境。
/// objectBoundingBox の単位は、箱の辺 + 値 × 箱の幅も f32 で計算する）。% は、書いた数 × 大きさ ÷ 100 を 1 段ごとに f32 で解く
/// （`pct-*`・既定の領域の `default-*`：触れるだけの辺が、重なる向きと離れる向き）。部分領域を書かない段は、
/// 入力の部分領域を、重なるかの決めごと受け継ぐ（`kept-*`：矩形から引き直した幅で比べ直さない）。壊れた幅・高さは 100%（`bad-*`：
/// 領域の端で切れるか、領域の外から始まって何も出さない。書いていない属性と違う絵になる形は `tests/svg/m4/e2/subregion-broken.svg`）。
#[test]
fn subregions_apart_from_the_region_match_chrome() {
    let bad = check(data::APART);
    assert!(bad.is_empty(), "{bad:#?}");
    assert_eq!(data::APART.len(), 51);
    assert!(data::APART.iter().all(|c| c.4 == 0));
}

/// feTile だけは、部分領域がユーザー単位で交わらなくても空にしない（Chrome も領域の外まで敷く。領域で切るのは ADR-208 (6)(h)）。
#[test]
fn tiles_apart_from_the_region_still_paint() {
    let doc = |fill: &str| {
        super::filter_image::doc64(
            "",
            &format!(
                "<filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"10.2\" y=\"6\" width=\"20.4\" height=\"24\" \
                 color-interpolation-filters=\"sRGB\"><feOffset x=\"14\" y=\"8\" width=\"6\" height=\"6\"/>{fill}</filter>\
                 <rect width=\"64\" height=\"40\" fill=\"#c30\" filter=\"url(#f)\"/>"
            ),
        )
    };
    let at = "x=\"30.6\" y=\"4\" width=\"20\" height=\"30\"";
    let painted = |s: &str| super::filter_image::draw(s).0.chunks(4).filter(|p| p[3] != 0).count();
    assert_eq!(painted(&doc(&format!("<feTile {at}/>"))), 24);
    assert_eq!(painted(&doc(&format!("<feOffset {at}/>"))), 0);
}
