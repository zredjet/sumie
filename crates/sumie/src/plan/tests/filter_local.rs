//! 局所の面（回転・斜めの下の filter）の最後の写しの重みを、Chrome 159 の出力と照らす。

use super::filter_image::check;

mod data;

/// sRGB に置いた画素（SourceGraphic か区画）は、画像と同じ 1/16 の重みの双線形（重みも和も切り捨て）で写し、Chrome と画素まで
/// 同じ（ぼかしは ±1）：8 つの変形・最後のプリミティブの種類・置く場所（filter の中身・要素を指す feImage・群・mask・marker）。pattern の
/// タイルの中でも、外に filter の中身の層があれば同じ（`in-TF`・`in-TFG`・`in-TFI`・`in-TIF`）。描く先で縮む面も、縁でない所は
/// 同じ（`squeezed-*`：領域が画面を覆う）。縮む向きの倍率が 0.8 より上（斜めなら 21.1002° まで）なら、縁も画素まで同じ
/// （`edge-under`：斜め 21°）。割り切れない拡大の下の直角の回しでは、画素が格子に乗り、隣の画素は混ざらない（`grid-*`）。
#[test]
fn stored_pixels_are_copied_with_sixteenths() {
    let bad = check(data::COPY);
    assert!(bad.is_empty(), "{bad:#?}");
    assert_eq!(data::COPY.len(), 33);
    // ぼかしと、縮めて回した面の 1 成分、割り切れない拡大の図形の縁だけは、値そのものの ±1 が残る
    let near = |n: &str| matches!(n, "blur" | "squeezed-squash" | "grid-quarter" | "grid-back");
    assert!(data::COPY.iter().all(|c| c.4 == u8::from(near(c.0))));
}

/// Chrome が矩形の被覆で切る縁（縮む向きの倍率が 0.8 を下回る面・ぼかし・feTile・値のまま通した要素の feImage）は、実数の重みのまま
/// （最大の差が 1/16 の重みより小さい）：中は画素まで同じで、縁の画素だけが違う（既知の差）。しきい値の 0.8 は、上の側を
/// `edge-under`、下の側を `edge-solid`（斜め 21.2° のべた塗り）が見張る。
#[test]
fn covered_edges_keep_real_weights() {
    let bad = check(data::EDGE);
    assert!(bad.is_empty(), "{bad:#?}");
    assert_eq!(data::EDGE.len(), 9);
    assert!(data::EDGE.iter().all(|c| c.4 <= 31));
}

/// 画素まで同じにはならないが、実数の重みのほうが近いもの：深さの上限で区画に置いた色の段（`chain`：32 段）と、要素を指す feImage
/// だけで終わる filter（`image-lone*`：Chrome は回した要素を描く先へ直に描き、層の画素を写さない。1/16 の重みでは最大 23）。
#[test]
fn values_closer_to_real_weights_keep_them() {
    let bad = check(data::NEAR);
    assert!(bad.is_empty(), "{bad:#?}");
    let most: Vec<(&str, u8)> = data::NEAR.iter().map(|c| (c.0, c.4)).collect();
    assert_eq!(most, [("chain", 5), ("image-lone", 18), ("image-lone-odd", 15)]);
}

/// 実数の重みで写すもの：pattern のタイルに直に置くもの（群・mask・marker・要素を指す feImage を挟んでも。`in-*`）と、どこでも、
/// 色の段・α だけのもの・空間の違う値を通したもの・linearRGB に置いた値・data: の画像の feImage（`raster-in` の縁は既知の差）。
#[test]
fn tiles_and_converted_values_are_copied_with_real_weights() {
    for cases in [data::FINE, data::IMGS] {
        let bad = check(cases);
        assert!(bad.is_empty(), "{bad:#?}");
    }
    assert_eq!((data::FINE.len(), data::IMGS.len()), (16, 2));
    assert!(data::FINE.iter().all(|c| c.4 <= 1));
    assert_eq!(data::IMGS[0].4, 1);
}

/// ほとんど整数の移動の写し（傾き・倍率と 1 の差・Chrome が写す層の左上の写り先と整数の差が .001 以下）は、重みを取らずに元の画素を
/// そのまま写す（`*-in`）。窓のすぐ外（`*-out`）はふつうの重み。層の左上は、中身を読まない値なら利用者の座標の原点
/// （`moved-*`：移動が回転の外か内か）、中身を読む値なら中身と結果の箱の左上の 1 画素外（`source-*`。feTile は中身だけ：
/// `tile-out`、in の feComposite は 2 つの入りの交わり：`cut-out`、ぼかしは ⌈3σ⌉ 広げ、feConvolveMatrix は部分領域の全体）。色の段・linearRGB の値・pattern のタイルの中も同じ。要素を指す feImage だけで終わるもの（`image-in`）は、Chrome が
/// 要素を描く先へ直に描くので、縦の細い線だけが違う（既知の差）。
#[test]
fn copies_close_to_whole_moves_take_the_pixels_as_they_are() {
    let bad = check(data::WINDOW);
    assert!(bad.is_empty(), "{bad:#?}");
    assert_eq!(data::WINDOW.len(), 20);
    let off: Vec<(&str, u8)> = data::WINDOW.iter().filter(|c| c.4 > 0).map(|c| (c.0, c.4)).collect();
    assert_eq!(off, [("linear-in", 1), ("tile-out", 1), ("image-in", 6)]);
}
