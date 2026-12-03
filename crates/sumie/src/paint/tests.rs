#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use super::*;

#[test]
fn div255_rounds_exactly() {
    for x in 0..=255u32 * 255 {
        let want = (f64::from(x) / 255.0).round() as u32;
        assert_eq!(div255(x), want, "{x}");
    }
}

#[test]
fn premultiplied_colors() {
    assert_eq!(premultiply([255.0, 0.0, 0.0, 1.0]), [255, 0, 0, 255]);
    assert_eq!(premultiply([255.0, 128.0, 0.0, 0.5]), [128, 64, 0, 128]);
    assert_eq!(premultiply([300.0, -5.0, f64::NAN, 2.0]), [255, 0, 0, 255]);
    let p = premultiply([200.0, 100.0, 50.0, 0.3]);
    assert!(p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3]);
}

#[test]
fn source_over() {
    let mut px = [0u8, 0, 255, 255, 10, 20, 30, 40];
    blend_span(&mut px, [255, 0, 0, 255], 255);
    assert_eq!(&px[0..4], &[255, 0, 0, 255]);
    // 半分の被覆：赤 128 と下の青の半分
    let mut px = [0u8, 0, 255, 255];
    blend_span(&mut px, [255, 0, 0, 255], 128);
    assert_eq!(px, [128, 0, 127, 255]);
    // 透明の上は src のまま
    let mut px = [0u8; 4];
    blend_span(&mut px, [100, 50, 0, 200], 255);
    assert_eq!(px, [100, 50, 0, 200]);
    // 被覆 0 は変えない
    let mut px = [1u8, 2, 3, 4];
    blend_span(&mut px, [255, 255, 255, 255], 0);
    assert_eq!(px, [1, 2, 3, 4]);
}

/// 細い線の単色の合成（ADR-185）：不透明で黒でない色は被覆で寄せ、黒と半透明は `d' = s + ⌊d × (256 − s_a) / 256⌋`。
/// Chrome の画素で確かめた値。
#[test]
fn hairline_source_over() {
    // 不透明度 0.13（α 33）の細い線を透明の上に同じ画素へ重ねていく列（Chrome の画素）
    let mut px = [0u8; 4];
    let mut got = Vec::new();
    for _ in 0..10 {
        blend_span_hair(&mut px, [33, 0, 0, 33], 255);
        got.push(px[3]);
    }
    assert_eq!(got, [33, 61, 86, 107, 126, 142, 156, 168, 179, 188]);
    // #c04020 の上に #3080c0 の不透明度 0.6（Chrome の画素 106・102・127）
    let mut px = [192u8, 64, 32, 255];
    blend_span_hair(&mut px, premultiply([48.0, 128.0, 192.0, 0.6]), 255);
    assert_eq!(px, [106, 102, 127, 255]);
    // 被覆 0 は変えない。どの組でも 255 を超えず、乗算済みのまま（色 ≤ α）
    let mut px = [9u8, 8, 7, 10];
    blend_span_hair(&mut px, [255, 255, 255, 255], 0);
    assert_eq!(px, [9, 8, 7, 10]);
    for sa in 0..=255u8 {
        for d in [0u8, 1, 128, 254, 255] {
            for cov in [1u8, 128, 255] {
                let mut px = [d, d, d, 255];
                blend_span_hair(&mut px, [sa, sa / 2, 0, sa], cov);
                assert!(px[0] <= px[3] && px[1] <= px[3] && px[2] <= px[3], "{sa} {d} {cov} {px:?}");
            }
        }
    }
    let mut px = [255u8; 4];
    blend_span_hair(&mut px, [255, 255, 255, 255], 255);
    assert_eq!(px, [255; 4]);
    // 不透明で黒でない色は被覆 X = cov + ⌊cov / 128⌋ で寄せる（Chrome の画素）。黒と半透明は上の式
    let hair = |d: [u8; 4], src: [u8; 4], cov: u8| {
        let mut px = d;
        blend_span_hair(&mut px, src, cov);
        px
    };
    let (white, bg, c) = ([255u8; 4], [192u8, 64, 32, 255], [48u8, 128, 192, 255]);
    assert_eq!(hair(white, c, 127), [152, 191, 223, 255]);
    assert_eq!(hair(white, c, 200), [92, 155, 205, 255]);
    assert_eq!(hair(white, c, 254), [48, 128, 192, 255]);
    assert_eq!(hair(bg, c, 64), [156, 80, 72, 255]);
    assert_eq!(hair(bg, c, 129), [118, 96, 113, 255]);
    assert_eq!(hair(bg, c, 254), [48, 127, 191, 255]);
    assert_eq!(hair(white, [1, 1, 1, 255], 255), [1, 1, 1, 255]);
    assert_eq!(hair(white, [1, 1, 1, 255], 200), [55, 55, 55, 255]);
    assert_eq!(hair(white, [0, 0, 0, 255], 255), [0, 0, 0, 255]);
    assert_eq!(hair(white, [0, 0, 0, 255], 254), [1, 1, 1, 255]);
    assert_eq!(hair(white, [0, 0, 0, 255], 200), [55, 55, 55, 255]);
    // 不透明の色でも乗算済みのまま（色 ≤ α）で、被覆 0 は変えない
    for cov in [0u8, 1, 127, 128, 255] {
        for d in [[0u8, 0, 0, 0], [10, 20, 30, 40], white] {
            let px = hair(d, [255, 0, 128, 255], cov);
            assert!(px[0] <= px[3] && px[1] <= px[3] && px[2] <= px[3], "{cov} {d:?} {px:?}");
        }
    }
    assert_eq!(hair(bg, c, 0), bg);
}
