//! 局所の面（回転・斜めの下の filter）の最後の写しの重みを、Chrome 159 の出力と照らす。

use super::filter_image::check;

mod data;

/// sRGB に置いた画素（SourceGraphic か区画）は、画像と同じ 1/16 の重みの双線形（重みも和も切り捨て）で写し、Chrome と画素まで
/// 同じ（ぼかしは ±1）：8 つの変形・最後のプリミティブの種類・置く場所（filter の中身・要素を指す feImage・群・mask・marker）。pattern の
/// タイルの中でも、外に filter の中身の層があれば同じ（`in-TF`・`in-TFG`・`in-TFI`・`in-TIF`）。描く先で縮む面も、縁でない所は
/// 同じ（`squeezed-*`：領域が画面を覆う）。縮む向きの倍率が 0.8 より上（斜めなら 21.1002° まで）なら、縁も画素まで同じ
/// （`edge-under`：斜め 21°）。
#[test]
fn stored_pixels_are_copied_with_sixteenths() {
    let bad = check(data::COPY);
    assert!(bad.is_empty(), "{bad:#?}");
    assert_eq!(data::COPY.len(), 31);
    // ぼかしと、縮めて回した面の 1 成分だけは、値そのものの ±1 が残る
    assert!(data::COPY.iter().all(|c| c.4 == u8::from(matches!(c.0, "blur" | "squeezed-squash"))));
}

/// Chrome が矩形の被覆で切る縁（縮む向きの倍率が 0.8 を下回る面・ぼかし・feTile）は、実数の重みのまま（1/16 の重みより近い）：中は
/// 画素まで同じで、縁の画素だけが違う（既知の差）。
#[test]
fn covered_edges_keep_real_weights() {
    let bad = check(data::EDGE);
    assert!(bad.is_empty(), "{bad:#?}");
    assert_eq!(data::EDGE.len(), 6);
    assert!(data::EDGE.iter().all(|c| c.4 <= 25));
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
