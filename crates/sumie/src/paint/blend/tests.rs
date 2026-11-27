#![allow(clippy::disallowed_macros, clippy::indexing_slicing)]

use super::*;

/// 不透明度の四捨五入と source-over（単位 A：.5 で α 128、.5 × .5 で 64）。
#[test]
fn opacity_and_over() {
    let mut d = [0u8; 4];
    composite(&mut d, &[0, 255, 0, 255], 128, BLEND_NORMAL);
    assert_eq!(d, [0, 128, 0, 128]);
    let mut d = [0u8; 4];
    composite(&mut d, &[0, 128, 0, 128], 128, BLEND_NORMAL);
    assert_eq!(d, [0, 64, 0, 64]);
    // 不透明な上は地を消す
    let mut d = [255u8, 0, 0, 255];
    composite(&mut d, &[0, 0, 255, 255], 255, BLEND_NORMAL);
    assert_eq!(d, [0, 0, 255, 255]);
}

/// 混ぜ方：不透明な地と上では B(Cb, Cs) そのもの、地が透明なら上のまま、上が透明なら地のまま。
#[test]
fn blend_modes() {
    let px = |b: u8, d: [u8; 4], s: [u8; 4]| {
        let mut d = d;
        composite(&mut d, &s, 255, b);
        d
    };
    // multiply：赤 × 緑 = 黒
    assert_eq!(px(1, [255, 0, 0, 255], [0, 255, 0, 255]), [0, 0, 0, 255]);
    // screen：赤 + 緑 = 黄
    assert_eq!(px(2, [255, 0, 0, 255], [0, 255, 0, 255]), [255, 255, 0, 255]);
    // difference：白 − 灰
    assert_eq!(px(10, [255, 255, 255, 255], [128, 128, 128, 255]), [127, 127, 127, 255]);
    // 地が透明なら上のまま
    assert_eq!(px(1, [0, 0, 0, 0], [0, 255, 0, 255]), [0, 255, 0, 255]);
    // 上が透明なら地のまま
    assert_eq!(px(1, [255, 0, 0, 255], [0, 0, 0, 0]), [255, 0, 0, 255]);
    // luminosity：赤の地に白の上 → 白の輝度
    assert_eq!(px(15, [255, 0, 0, 255], [255, 255, 255, 255]), [255, 255, 255, 255]);
    // plus-lighter：和を頭打ち
    assert_eq!(px(16, [200, 0, 0, 200], [100, 50, 0, 100]), [255, 50, 0, 255]);
    // どの混ぜ方も、乗算済みの色は α を超えない
    for b in 0..=16u8 {
        let o = px(b, [10, 200, 30, 210], [100, 5, 90, 120]);
        assert!(o[0] <= o[3] && o[1] <= o[3] && o[2] <= o[3], "{b} {o:?}");
    }
}
