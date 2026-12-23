//! feDisplacementMap の式の試験（M4 の単位 E2c。ADR-214）：形（scale・単位・倍率・チャンネル）・チャンネルの値・読む画素の式と
//! 層の原点・層の箱・丸めずに読める箱・地図が届くか・読む箱と届く箱（総当たり）・手間の式。

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::float_cmp,
    reason = "試験"
)]

use super::*;
use crate::cancel::Never;
use crate::filter::{K_EMPTY, PRIM_ZERO, color};
use crate::geom::Transform;

/// feDisplacementMap 1 つの filter を持つ木の、形を決めた計画のプリミティブ（単位の幅 `unit`・軸ごとの倍率 `ms`）。
fn shaped(attrs: &str, unit: f64, ms: [f64; 2]) -> PlanPrim {
    let src = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"8\" height=\"8\"><filter id=\"f\"><feDisplacementMap in2=\"SourceGraphic\" {attrs}/></filter>\
         <rect width=\"4\" height=\"4\" filter=\"url(#f)\"/></svg>"
    );
    let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
    let t = d.build(&crate::fuzzing::fuzz_resources(), &Never).unwrap();
    let p = t.prims.as_slice()[0];
    let s = p.nums[0] as usize;
    let cx = PrimCx { m: Transform::IDENTITY, ms, unit: [0.0, 0.0, unit, 7.0], region: [0.0; 4], sub: None };
    let mut q = PRIM_ZERO;
    shape(&p, &t.prim_nums.as_slice()[s..s + p.nums[1] as usize], &cx, &mut q);
    q
}

/// ずらしの大きさは scale × 単位の幅（x も y も）× 軸ごとの倍率（反転なら負）。チャンネルは R・G・B・A だけで、ほかは A。
/// f32 で有限でなければ全体が透明。
#[test]
fn shapes_follow_the_scale_the_unit_and_the_selectors() {
    let p = shaped("scale=\"3\" xChannelSelector=\"G\" yChannelSelector=\"B\"", 1.0, [2.0, -1.5]);
    assert_eq!((p.kind, p.frac, p.edge, p.keep), (super::super::K_DISP, [6.0, -4.5], 1, 2));
    assert_eq!(p.d, [4, 3]);
    // objectBoundingBox：y も箱の幅
    assert_eq!(shaped("scale=\".5\"", 40.0, [1.0, 1.0]).frac, [20.0, 20.0]);
    for (s, k) in [("R", 0), ("G", 1), ("B", 2), ("A", 3), ("r", 3), ("", 3), (" R", 3), ("RG", 3)] {
        assert_eq!(shaped(&format!("xChannelSelector=\"{s}\""), 1.0, [1.0; 2]).edge, k, "{s:?}");
        assert_eq!(shaped(&format!("yChannelSelector=\"{s}\""), 1.0, [1.0; 2]).keep, k, "{s:?}");
    }
    let p = shaped("", 1.0, [1.0; 2]);
    assert_eq!((p.kind, p.frac, p.d, p.edge, p.keep), (super::super::K_DISP, [0.0; 2], [1, 1], 3, 3));
    for (s, unit, ms) in [("3e38", 2.0, [1.0, 1.0]), ("3e38", 1.0, [1.0, -2.0]), ("1", 1e30, [1e30, 1.0])] {
        assert_eq!(shaped(&format!("scale=\"{s}\""), unit, ms).kind, K_EMPTY, "{s} {unit} {ms:?}");
    }
}

/// 地図の値：乗算を外した成分（α が 0 なら 0）、A は α そのもの。
#[test]
fn channels_are_unpremultiplied() {
    let c = [0.25, 0.1, 0.0, 0.5];
    assert_eq!([0, 1, 2, 3, 4].map(|k| channel(c, k)), [0.5, 0.2, 0.0, 0.5, 0.5]);
    assert_eq!([0, 1, 2, 3].map(|k| channel([0.0; 4], k)), [0.0; 4]);
    // 8 ビットの値：成分と α が同じならちょうど 1
    for a in 1..=255u8 {
        let v = f32::from(a) * INV255;
        assert_eq!(channel([v, 0.0, v, v], 0), 1.0);
    }
    // 丸めずに読む値の誤差で 1 を超えても、1 で頭打ち
    assert_eq!(channel([0.500_001, 0.0, 0.0, 0.5], 0), 1.0);
}

/// 読む画素：動かした画素の中心の入る画素。位置がちょうど整数なら小さい側。
#[test]
fn sources_take_the_pixel_under_the_moved_center() {
    // c = 0.5 は動かない。c = 1・0 は ±E/2
    for p in [-7, 0, 5, 1000] {
        assert_eq!(source(p, 0.5, 1e30, (0, 0)), p);
        assert_eq!([source(p, 1.0, 10.0, (0, 0)), source(p, 0.0, 10.0, (0, 0))], [p + 5, p - 5]);
        // 奇数の E：位置がちょうど整数（p + 0.5 + 2.5 = p + 3）→ 小さい側の画素 p + 2
        assert_eq!([source(p, 1.0, 5.0, (0, 0)), source(p, 0.0, 5.0, (0, 0))], [p + 2, p - 3]);
        assert_eq!([source(p, 1.0, 5.1, (0, 0)), source(p, 0.0, 4.9, (0, 0))], [p + 3, p - 2]);
        assert_eq!(source(p, 1.0, -10.0, (0, 0)), p - 5);
    }
    // 途方もない大きさでも、箱の座標より遠くへ出るだけ
    for e in [1e9f32, 1e20, f32::MAX, -f32::MAX] {
        let far = super::super::BOX as u64;
        assert!(
            source(3, 1.0, e, (0, 0)).unsigned_abs() > far && source(3, 0.0, e, (1, 0)).unsigned_abs() > far,
            "{e}"
        );
    }
}

/// 層の原点は、位置がちょうど整数に近い所の f32 の丸めだけを変える：原点の違いで読む画素が違うのは、実数の位置が整数のごく
/// 近くのときだけで、違っても隣。2 つの原点のどちらが大きくても、位置が 2 の冪の境を越えて端数が消える所で変わる。
#[test]
fn origins_only_move_ties() {
    let mut r = Rng(0x51f1_5eed_0000_0007);
    let mut moved = [0; 2];
    for n in 0..200_000 {
        let (p, e, k) = (r.below(4000) - 1000, r.below(801) - 400, r.below(200) - 60);
        let c = f32::from(r.below(256) as u8) * INV255;
        let side = usize::from(n % 2 == 0);
        let (a, b) = (source(p, c, e as f32, (0, 0)), source(p, c, e as f32, [(k, 0), (0, k)][side]));
        let at = p as f64 + 0.5 + (f64::from(c) - 0.5) * e as f64;
        if a != b {
            moved[side] += 1;
            assert!((a - b).abs() == 1 && (at - at.round()).abs() < 1e-3, "{p} {c} {e} {k}");
        } else {
            assert!((a as f64 + 0.5 - at).abs() < 0.5 + 1e-3, "{p} {c} {e}");
        }
    }
    assert!(moved.iter().all(|&n| n > 0), "{moved:?}");
}

/// `(x0, y0, x1, y1)` の箱。
fn bx(x0: i64, y0: i64, x1: i64, y1: i64) -> PixelBox {
    PixelBox { x0, y0, x1, y1 }
}

/// 格子の要る範囲 `out` の [`super::settle`]。
fn settle(
    prims: &mut [PlanPrim],
    inputs: &[u32],
    out: PixelBox,
    from: (PixelBox, bool),
    budget: &Budget<'_>,
) -> Result<(PixelBox, PixelBox, bool), Error> {
    super::settle(prims, inputs, super::super::OutEdge { need: out, local: None, read: out }, from, budget)
}

/// 種類 `kind`・部分領域 `sub` のプリミティブ。
fn prim(kind: u8, sub: PixelBox) -> PlanPrim {
    let mut p = PRIM_ZERO;
    (p.kind, p.sub) = (kind, sub);
    if kind == super::super::K_DISP {
        content(&mut p, (None, false), PixelBox::EMPTY);
    }
    p
}

/// 上限のない勘定。
fn budget() -> Budget<'static> {
    Budget::new(crate::error::Stage::Plan, u64::MAX, u64::MAX, &Never)
}

/// 層の原点：結果の側は、[`settle`] が返した層の箱の左上の 1 画素外。`in` の側は、`in` の層の箱と、出る箱を ⌈|E|/2⌉ 広げた箱の
/// 交わりの左上の 1 画素外（画像の区画をそのまま読むなら `in` の層の箱の左上、中身をずらしただけならずらす前の中身の層の座標）。
#[test]
fn origins_follow_the_layers() {
    let far = bx(-900, -900, 500, 500);
    // `in` の値の元、`in` の箱、出る箱、層の箱
    let at = |own: u8, a: PixelBox, out: PixelBox, layer: PixelBox| {
        let mut blur = prim(super::super::K_BLUR, far);
        (blur.vbase, blur.vsrc, blur.crop) = (super::super::V_SLOT, 0, far);
        let mut p = prim(super::super::K_DISP, far);
        (p.frac, p.mid, p.tile, p.flat) = ([25.0, -8.0], a, out, own);
        origin(&[blur], &p, (Some(0), 1), layer)
    };
    let (a, one) = (bx(10, -20, 90, 90), bx(1, 1, 1, 1));
    // `in` の側：左上の 1 画素外。出る箱が内なら 13・4 だけ外
    assert_eq!(at(0, a, far, one), [-9.0, 21.0, 0.0, 0.0]);
    assert_eq!(at(0, far, bx(3, 4, 90, 90), one), [11.0, 1.0, 0.0, 0.0]);
    // 画像の区画をそのまま読むなら左上そのもの
    assert_eq!(at(F_RAW, a, bx(30, 30, 90, 90), one), [-10.0, 20.0, 0.0, 0.0]);
    // 結果の側
    assert_eq!(at(0, a, far, bx(-7, 12, 90, 90)), [-9.0, 21.0, 8.0, -11.0]);
    // 中身をずらしただけの `in`：層の箱の左上からずらしを引く。`in` に要る箱が層の全体なら 1 画素外、層の内なら要る箱から
    let lazy = |shift: [i64; 2], out: PixelBox, layer: PixelBox| {
        let mut o = prim(K_SHIFT, far);
        (o.vbase, o.vshift, o.crop) = (super::super::V_SOURCE, shift, far);
        let mut p = prim(super::super::K_DISP, far);
        (p.frac, p.mid, p.tile, p.flat) = ([25.0, -8.0], a, out, 0);
        let v = origin(&[o], &p, (Some(0), 1), layer);
        [v[0], v[1]]
    };
    let base = bx(-6, 9, 40, 40);
    assert_eq!([lazy([0, 0], far, base), lazy([5, -7], far, base)], [[7.0, -8.0], [2.0, -1.0]]);
    // 右の辺だけが要る箱からはみ出しても、層の全体ではなくなる
    assert_eq!(lazy([0, 0], bx(-900, -900, 20, 500), base), [6.0, -9.0]);
    // x：20 − 13 − 5 = 2、y：30 − 4 + 7 = 33（層の内）
    assert_eq!(lazy([5, -7], bx(20, 30, 90, 90), base), [-7.0, -26.0]);
    let source = {
        let mut p = prim(super::super::K_DISP, far);
        (p.frac, p.mid, p.tile, p.flat) = ([25.0, -8.0], a, far, 0);
        origin(&[], &p, (Some(IN_SOURCE_GRAPHIC), 0), base)
    };
    assert_eq!(source, [7.0, -8.0, 7.0, -8.0]);
    // 箱の座標の下の端では、位置と原点の和が 2²³ 未満になるように頭打ち
    let top = super::super::BOX;
    let low = bx(-(top as i64), -(top as i64) + 2, 500, 500);
    assert_eq!(at(0, low, low, low), [top, top - 1.0, top, top - 1.0]);
}

/// 値の元の印：画像の区画をそのまま読むか。色の段・feOffset・feDisplacementMap は 1 つ目の入りの印を残し、ほかは残さない。
#[test]
fn value_sources_pass_through_the_primitives() {
    let of = |kind: u8| source_of(&prim(kind, GEOM), F_RAW);
    assert_eq!([K_FLOOD, super::super::K_RASTER].map(|k| source_of(&prim(k, GEOM), 0)), [0, F_RAW]);
    assert_eq!([K_SHIFT, K_COLOR, super::super::K_DISP].map(of), [F_RAW; 3]);
    assert_eq!([super::super::K_MERGE, super::super::K_BLUR, K_TILE, super::super::K_MIX].map(of), [0; 4]);
    // 連鎖の中：feDisplacementMap の読み手は画像の区画の印を受け継がない。替えた feOffset の読み手は受け継ぐ
    let sub = bx(0, 0, 60, 40);
    let chain = |x: i64| {
        let mut image = prim(super::super::K_RASTER, sub);
        (image.place, image.sample) = ([0.0, 0.0, 60.0, 40.0], super::super::SAMPLE_NEAR);
        let mut map = prim(K_FLOOD, bx(x, 0, x + 9, 40));
        map.color = [0.5, 0.5, 0.5, 1.0];
        let mut p = prim(super::super::K_DISP, sub);
        (p.inputs, p.frac, p.d) = ([0, 2], [6.0; 2], [reach(6.0); 2]);
        let mut q = p;
        q.inputs = [2, 2];
        let mut prims = vec![image, map, p, q];
        settle(&mut prims, &[0, 1, 2, 0], sub, (sub, false), &budget()).unwrap();
        [prims[2].flat, prims[3].flat]
    };
    assert_eq!([chain(20), chain(90)], [[F_RAW, 0], [F_STILL | F_RAW, F_RAW]]);
}

/// 層の箱：プリミティブの種類ごと（自分の部分領域で切る）。
#[test]
fn layer_boxes_follow_each_primitive() {
    let sub = bx(-50, -50, 50, 50);
    let (a, b) = (bx(0, 0, 10, 10), bx(5, -5, 20, 8));
    let none = PixelBox::EMPTY;
    let run = |a: PixelBox, b: PixelBox, set: &dyn Fn(&mut PlanPrim)| {
        let mut p = prim(K_FLOOD, sub);
        set(&mut p);
        span(&p, &[a, b, a.union(&b)])
    };
    let both = bx(0, -5, 20, 10);
    let kind = |k: u8, aux: u32| run(a, b, &move |p| (p.kind, p.aux) = (k, aux));
    // 決まった色・画像・要素・照明・ノイズは部分領域。描けない層は keep のときだけ
    for k in [K_FLOOD, super::super::K_RASTER, super::super::K_ELEMENT, super::super::K_LIGHT, super::super::K_TURB] {
        assert_eq!(kind(k, 0), sub, "{k}");
    }
    let empty = |keep: u8| run(a, b, &move |p| (p.kind, p.keep) = (K_EMPTY, keep));
    assert_eq!([empty(0), empty(1)], [none, sub]);
    // ずらし・影：端数は外へ丸める。整数に近いずらしは整数。空は空
    for k in [K_SHIFT, super::super::K_SHADOW] {
        let moved = |a: PixelBox, d: [f64; 2]| run(a, none, &move |p| (p.kind, p.frac) = (k, d));
        assert_eq!(moved(a, [3.0, -4.0]), bx(3, -4, 13, 6));
        assert_eq!(moved(a, [2.4, -0.6]), bx(2, -1, 13, 10));
        assert_eq!(moved(a, [2.6, -2.4]), bx(2, -3, 13, 8));
        assert_eq!(moved(a, [2.0004, 1.9996]), bx(2, 2, 12, 12));
        assert_eq!(moved(none, [2.4, 2.4]), none);
        assert_eq!(moved(a, [45.0, 0.0]), bx(45, 0, 50, 10));
    }
    // 色の段：透明を塗るなら部分領域
    let color = |clear: u8| run(a, b, &move |p| (p.kind, p.clear) = (K_COLOR, clear));
    assert_eq!([color(0), color(1)], [sub, a]);
    // 重ね：入りの和。影だけがある重ねは部分領域の全体
    let merge = super::super::K_MERGE;
    assert_eq!(kind(merge, 0), both);
    let shadow = |a: PixelBox, b: PixelBox| run(a, b, &move |p| (p.kind, p.aux) = (merge, super::super::MERGE_SHADOW));
    assert_eq!([shadow(a, b), shadow(a, none), shadow(none, none)], [both, sub, none]);
    // 合成
    let mix = super::super::K_MIX;
    let ops = [super::super::MIX_IN, super::super::MIX_OUT, super::super::MIX_ATOP, super::super::MIX_XOR, 0, 16];
    assert_eq!(ops.map(|w| kind(mix, w)), [bx(5, 0, 10, 8), a, b, both, both, both]);
    let arith = |k: [f64; 4]| run(a, b, &move |p| (p.kind, p.aux, p.color) = (mix, super::super::MIX_ARITHMETIC, k));
    assert_eq!(arith([0.0, 0.0, 0.0, 0.1]), sub);
    assert_eq!(arith([1.0, 1.0, 1.0, 0.0]), both);
    assert_eq!(arith([1.0, 1.0, 0.0, 0.0]), a);
    assert_eq!(arith([1.0, 0.0, 1.0, 0.0]), b);
    assert_eq!(arith([1.0, 0.0, 0.0, 0.0]), bx(5, 0, 10, 8));
    assert_eq!(arith([0.0; 4]), none);
    // ぼかし・形態・feDisplacementMap（⌈|E|/2⌉）・核・タイル
    assert_eq!(run(a, b, &|p| (p.kind, p.r3) = (super::super::K_BLUR, [3, 6])), bx(-3, -6, 13, 16));
    let morph = |aux: u32| run(a, b, &move |p| (p.kind, p.aux, p.d) = (super::super::K_MORPH, aux, [2, 3]));
    assert_eq!([morph(super::super::MORPH_DILATE), morph(0)], [bx(-2, -3, 12, 13), bx(2, 3, 8, 7)]);
    let disp = |e: [f64; 2]| run(a, b, &move |p| (p.kind, p.frac, p.d) = (super::super::K_DISP, e, e.map(reach)));
    assert_eq!([disp([6.0, -7.0]), disp([0.0; 2])], [bx(-3, -4, 13, 14), a]);
    let conv = |bias: f64, keep: u8| {
        run(a, b, &move |p| {
            (p.kind, p.keep, p.color, p.d) = (super::super::K_CONV, keep, [bias, 0.0, 0.0, 0.0], [3, 3]);
            (p.r3, p.edge) = ([1, 1], 0xff);
        })
    };
    assert_eq!([conv(0.5, 0), conv(0.5, 1), conv(0.0, 0)], [sub, bx(-1, -1, 11, 11), bx(-1, -1, 11, 11)]);
    let tile = |keep: u8| run(a, b, &move |p| (p.kind, p.keep) = (K_TILE, keep));
    assert_eq!([tile(0), tile(1)], [none, sub]);
    // 形を決める段（[`layer`]）：タイルが塗るのは、入りの層の箱がタイルにかかるとき。feDisplacementMap は、地図が部分領域の外か、
    // `in` を ⌈|E|/2⌉ 広げた箱の外なら feOffset
    let laid = |kind: u8, a: PixelBox, b: PixelBox| {
        let mut p = prim(kind, sub);
        (p.tile, p.frac, p.d) = (bx(8, 0, 20, 20), [7.0; 2], [reach(7.0); 2]);
        layer(0, &mut p, &[a, b, a.union(&b)]);
        (p.kind, p.zone)
    };
    assert_eq!([laid(K_TILE, a, none).1, laid(K_TILE, bx(0, 0, 8, 9), none).1], [sub, none]);
    let disp = super::super::K_DISP;
    let edge = bx(30, 0, 48, 10);
    assert_eq!([49, 50].map(|x| laid(disp, edge, bx(x, 0, 60, 9)).0), [disp, K_SHIFT]);
    assert_eq!([13, 14].map(|x| laid(disp, a, bx(x, 0, 60, 9)).0), [disp, K_SHIFT]);
}

/// 地図を丸めずに読める箱：値を通すだけのプリミティブごと（入りの箱と印・入りの層の箱・要る範囲 → 箱と印）。
#[test]
fn unrounded_maps_cover_a_box() {
    let sub = bx(-50, -50, 50, 50);
    let (c, layer, inner) = (bx(0, 0, 30, 20), bx(2, 2, 26, 26), bx(5, 5, 9, 9));
    // 要る範囲 `need`、入りの部分領域は `sub`
    let of = |c: Cover, cross: bool, (layer, need): (PixelBox, PixelBox), set: &dyn Fn(&mut PlanPrim)| {
        let mut p = prim(K_FLOOD, sub);
        (p.place, p.crop) = (corners(layer), need);
        set(&mut p);
        unpacked(cover(&p, c, cross, (sub, sub, ALL)).0)
    };
    let (raw, image, bent, done) = ((ALL, RAW), (ALL, RAW | IMAGE), (c, WIDE | BENT), (ALL, RAW | DONE));
    assert_eq!(of(raw, false, (layer, sub), &|_| ()), (sub, 0));
    // 透明を透明のまま返す色の段：箱を受け継ぐ。要る範囲に入りの層の箱の外があれば穴の印。置いた値は限りなしから始め直す
    let keep = |c: Cover, layer: PixelBox| of(c, false, (layer, sub), &|p| (p.kind, p.clear) = (K_COLOR, 1));
    assert_eq!([keep(raw, sub), keep(image, sub), keep(done, sub), keep(raw, layer)], {
        [(ALL, 0), (ALL, 0), (ALL, 0), (ALL, HOLE)]
    });
    assert_eq!(of(raw, false, (layer, inner), &|p| (p.kind, p.clear) = (K_COLOR, 1)), (ALL, 0));
    // 折り返した 8 ビットの値は穴のあるもの
    assert_eq!(keep((c, RAW), sub), (c, HOLE));
    // 拡大・縮小・反転して置いた画像と、端数でずらした 8 ビットの値は、もう動かせない。等倍の画像をずらしたものは 4 辺とも要る
    assert_eq!(keep(bent, sub), (c, SLID | WIDE));
    assert_eq!(keep((c, RAW | SLED | WIDE_X), sub), (c, SLID | WIDE_X));
    assert_eq!(keep((c, RAW | SLED | IMAGE | WIDE_X), sub), (c, SLID | WIDE));
    assert_eq!(keep((c, RAW | SLED | DONE | WIDE_Y), sub), (c, SLID | WIDE_Y));
    // 箱のある値を端数でずらしたもの：少しも切れていなければ、縁の軸を覆っても丸めない
    assert_eq!(keep((c, SLID | RIM_X0 | RIM_Y1), sub), (c, SLID));
    assert_eq!(keep((c, SLID | KEPT | RIM_X0), sub), (c, SLID | WIDE_X));
    assert_eq!(keep((c, SLID | KEPT | RIM_X1 | RIM_Y0), sub), (c, SLID | WIDE));
    // 部分領域が、覆う軸で箱を切れば、収まるときだけ。ほかの軸で切れても変わらない
    let long = (bx(-60, 0, 30, 20), RAW | SLED);
    assert_eq!(keep((long.0, long.1 | WIDE_X), sub), (bx(-50, 0, 30, 20), SLID));
    assert_eq!(keep((long.0, long.1 | WIDE_Y), sub), (bx(-50, 0, 30, 20), SLID | WIDE_Y));
    // 透明を塗る色の段：自分の部分領域。もう動かせない印と穴の印は、要る範囲が入りの箱に収まるときだけ残る
    let paint =
        |c: Cover, layer: PixelBox, need: PixelBox| of(c, false, (layer, need), &|p| (p.kind, p.clear) = (K_COLOR, 0));
    assert_eq!([paint(raw, layer, sub), paint(raw, sub, sub), paint(done, sub, sub)], {
        [(sub, HOLE), (sub, 0), (sub, 0)]
    });
    // 引き伸ばした画像は、どこまで読んでももう動かせない（等倍のまま反転したものは、収まるか覆うときだけ）
    let mirror = (c, WIDE | BENT | MIRRORED);
    let spill = bx(-3, 5, 9, 9);
    assert_eq!([inner, sub, spill].map(|need| paint(bent, sub, need)), [(sub, SLID); 3]);
    assert_eq!([inner, sub, spill].map(|need| paint(mirror, sub, need)), [(sub, SLID), (sub, SLID), (sub, 0)]);
    assert_eq!([paint((c, HOLE), sub, inner), paint((c, HOLE), sub, sub)], [(sub, HOLE), (sub, 0)]);
    assert_eq!([paint((c, SLID | OPEN), sub, inner), paint((c, SLID | OPEN), sub, sub)], [(sub, SLID), (sub, 0)]);
    // 色の空間の変換は、入りに色の段を通すのと同じ。等倍の画像をじかに動かすときだけは、4 辺とも要る
    let both = |v: Cover| {
        let set = |p: &mut PlanPrim| (p.kind, p.frac, p.shift) = (K_SHIFT, [2.4, 3.0], [2, 3]);
        [of(v, true, (layer, sub), &set), of(tint(v), false, (layer, sub), &set)]
    };
    for v in [raw, bent, done, (c, RAW), (c, RAW | SLED | WIDE_X), (c, SLID | KEPT | RIM_X0), (c, HOLE)] {
        let [a, b] = both(v);
        assert_eq!(a, b, "{v:?}");
    }
    assert_eq!(both(image), [WIDE, WIDE_X].map(|w| (bx(4, 5, 29, 29), SLID | w)));
    // 整数の feOffset：箱ごと動く。等倍の画像の印は消え、要る範囲に入りの層の箱の外があれば穴の印
    let slide = |c: Cover, d: [f64; 2]| {
        of(c, false, (layer, inner), &move |p| {
            (p.kind, p.frac, p.shift) = (K_SHIFT, d, d.map(super::super::round_shift))
        })
    };
    assert_eq!([slide(raw, [0.0; 2]), slide(image, [3.0, -2.0])], [raw; 2]);
    assert_eq!(slide((c, HOLE | SLID), [3.0, -2.0]), (bx(3, -2, 33, 18), HOLE | SLID));
    assert_eq!(slide(bent, [3.0, 0.0]), (bx(3, 0, 33, 20), WIDE | BENT));
    assert_eq!(slide((c, RAW | SLED | WIDE), [25.0, 0.0]), (bx(25, 0, 50, 20), RAW | SLED));
    let zero = |layer: PixelBox| of((c, 0), false, (layer, sub), &|p| p.kind = K_SHIFT).1;
    assert_eq!([zero(layer), zero(sub)], [HOLE, 0]);
    // 端数の feOffset：限りなしの値は、入りの層の箱を動かして外へ丸めた箱。端数の軸の辺を両側とも覆ってもよい
    assert_eq!(slide(raw, [2.4, 0.0]), (bx(4, 2, 29, 26), RAW | SLED | WIDE_X));
    assert_eq!(slide(raw, [0.0, -0.6]), (bx(2, 1, 26, 26), RAW | SLED | WIDE_Y));
    assert_eq!(slide(image, [0.6, 2.4]), (bx(2, 4, 27, 29), RAW | SLED | IMAGE | WIDE));
    // 8 ビットのままの値は何度でも、色の段を通った限りなしの値は 1 度だけ
    assert_eq!(slide((c, RAW | SLED | WIDE_X), [2.4, 0.0]), (bx(4, 2, 29, 26), RAW | SLED | WIDE_X));
    assert_eq!(slide(bent, [2.4, 0.0]), (bx(4, 2, 29, 26), RAW | SLED | WIDE_X));
    assert_eq!(slide((ALL, 0), [2.4, 0.0]), (bx(4, 2, 29, 26), SLID | WIDE_X));
    // もう動かせない値は、8 ビットに置いてから動かす。置いた値の印は残る
    assert_eq!(slide((c, SLID | WIDE_X), [2.4, 0.0]), (bx(4, 2, 29, 26), RAW | SLED | DONE | WIDE_X));
    assert_eq!(slide(done, [0.0, 2.4]), (bx(2, 4, 26, 29), RAW | SLED | DONE | WIDE_Y));
    // 箱のある値（決まった色など）は、画素の欠ける側の 1 画素を除き、縁（正なら始めの辺、負なら終わりの辺）の印を付ける
    let hem = SLID | OPEN | KEPT;
    assert_eq!(slide((c, 0), [2.4, 0.0]), (bx(3, 0, 32, 20), hem | RIM_X0));
    assert_eq!(slide((c, HOLE), [0.0, 2.4]), (bx(0, 3, 30, 22), hem | RIM_Y0));
    assert_eq!(slide((c, HOLE | TURNED), [2.6, -0.4]), (bx(3, 0, 32, 19), hem | RIM_X0 | RIM_Y1));
    assert_eq!(slide((c, 0), [-0.6, 0.6]), (bx(0, 1, 29, 20), hem | RIM_X1 | RIM_Y0));
    // 部分領域が縁を切れば、その縁の印は消える。少しでも切れれば「切られていない」印も消える
    assert_eq!(slide((bx(-50, 0, 50, 20), 0), [-0.4, 0.0]), (bx(-50, 0, 49, 20), SLID | OPEN | RIM_X1));
    assert_eq!(slide((bx(20, 0, 50, 20), 0), [2.4, 0.0]), (bx(23, 0, 50, 20), SLID | OPEN | RIM_X0));
    let rims = SLID | KEPT | RIM_X0 | RIM_Y0 | RIM_X1 | RIM_Y1;
    let trim = |by: PixelBox| of((c, rims), false, (sub, inner), &move |p| (p.kind, p.sub) = (K_SHIFT, by));
    assert_eq!(trim(bx(-1, -1, 31, 21)), (c, rims));
    assert_eq!([trim(c), trim(bx(0, -1, 31, 20))], [(c, SLID | TORN), (c, SLID | TORN | RIM_Y0 | RIM_X1)]);
    // 何も折り返さないタイル：受け継ぐ。端数でずらした縁が残れば置く
    let tile = |c: Cover, pass: u8, t: PixelBox, from: PixelBox| {
        let mut p = prim(K_TILE, sub);
        (p.pass, p.tile, p.place, p.crop) = (pass, t, corners(layer), inner);
        unpacked(cover(&p, c, false, (from, from, ALL)).0)
    };
    let t = bx(1, 1, 20, 20);
    assert_eq!([raw, (c, 0), (c, SLID)].map(|c| tile(c, 1, t, sub)), [raw, (c, 0), (c, SLID)]);
    assert_eq!([RIM_X0, RIM_Y0, RIM_X1, RIM_Y1].map(|m| tile((c, SLID | m), 1, t, sub)), [(sub, RAW | DONE); 4]);
    // 要る範囲が 1 周期に収まるタイルは、周期の倍数だけ動かして通す。値だけが収まるなら（1）、折り返したものとして読む
    let turns = |c: Cover, pass: u8, edge: u8| {
        let mut p = prim(K_TILE, sub);
        (p.pass, p.edge, p.shift, p.tile, p.place, p.crop) = (pass, edge, [19, -19], t, corners(layer), inner);
        unpacked(cover(&p, c, false, (sub, sub, ALL)).0)
    };
    let turn = |c: Cover, edge: u8| turns(c, 0, edge);
    let by = bx(19, -19, 49, 1);
    assert_eq!([turn(raw, 1), turn(raw, 2)], [raw; 2]);
    assert_eq!([turn((c, SLID), 1), turn((c, SLID), 2), turn((c, 0), 1)], [(sub, RAW | DONE), (by, SLID), (sub, HOLE)]);
    // Chrome の要る範囲が折り返さなければ動かして通し、折り返すなら丸める値は 8 ビットに置いたものになる
    assert_eq!([(c, 0), (c, SLID), raw].map(|c| turns(c, 1, 1)), [(by, 0), (by, SLID | RAW | DONE), raw]);
    assert_eq!(turn((c, SLID | RIM_X0), 2), (sub, RAW | DONE));
    // 折り返すタイル：8 ビットの値は 8 ビットのまま。穴のない値で、箱が折り返す矩形を覆えば部分領域。ほかは 8 ビットに置く
    assert_eq!([raw, done].map(|c| tile(c, 0, t, sub)), [(sub, RAW | TURNED), (sub, RAW | DONE | TURNED)]);
    assert_eq!([(ALL, 0), (c, 0)].map(|c| tile(c, 0, t, sub)), [(sub, HOLE | TURNED); 2]);
    assert_eq!([(ALL, HOLE), (c, SLID), bent].map(|c| tile(c, 0, t, sub)), [(sub, RAW | DONE | TURNED); 3]);
    // 折り返す矩形は、入りの部分領域（filter の領域で切ったもの）で切って比べる
    let wide = bx(1, 1, 31, 20);
    assert_eq!(
        [wide, bx(1, 1, 30, 20)].map(|from| tile((c, 0), 0, wide, from)),
        [(sub, RAW | DONE | TURNED), (sub, HOLE | TURNED)]
    );
    // 折り返す矩形が比べる箱からはみ出せば、8 ビットに置く
    let out = |c: Cover, base: PixelBox| {
        let mut p = prim(K_TILE, sub);
        (p.tile, p.place, p.crop) = (t, corners(layer), inner);
        unpacked(cover(&p, c, false, (sub, sub, base)).0)
    };
    assert_eq!(
        [t, bx(2, 1, 20, 20), bx(1, 1, 20, 19)].map(|b| out((c, 0), b).1),
        [HOLE, RAW | DONE, RAW | DONE].map(|m| m | TURNED)
    );
    assert_eq!(out(raw, inner), (sub, RAW | TURNED));
    // 印の置き場の往復（印はすべて）
    for on in (0..24).map(|k| 1u32 << k).chain([0, (1 << 24) - 1]) {
        for b in [c, ALL, bx(-super::super::BOX as i64, -3, 0, super::super::BOX as i64)] {
            assert_eq!(unpacked(packed((b, on))), (b, on));
        }
    }
}

/// 折り返す矩形と比べる箱：値の元の層の箱（決まった色は、中身を置く層の箱）を、値を通すだけの段がずらした分だけ動かす。
#[test]
fn tiles_compare_with_the_layer_the_value_came_from() {
    let (sub, base, layer) = (bx(-50, -50, 50, 50), bx(1, 2, 30, 20), bx(5, 5, 9, 9));
    let step = |kind: u8, by: [i64; 2]| {
        let mut p = prim(kind, sub);
        (p.shift, p.frac, p.place) = (by, by.map(|v| v as f64), corners(layer));
        p
    };
    let pass = |pass: u8, edge: u8| {
        let mut p = step(K_TILE, [7, -8]);
        (p.pass, p.edge) = (pass, edge);
        p
    };
    // 並び `chain` のあとの feTile の箱（塗る色の段のあとの層の箱は、部分領域まで広がる）
    let after = |chain: &[PlanPrim]| {
        let mut prims = chain.to_vec();
        for i in 1..prims.len() {
            let b = base_in(&prims, &prims[i], (Some(i as u32 - 1), i), base);
            prims[i].color = carry(&prims[i], b);
        }
        let (i, mut last) = (prims.len(), step(K_TILE, [0; 2]));
        last.place = corners(sub);
        base_in(&prims, &last, (Some(i as u32 - 1), i), base)
    };
    let (flood, color, off) = (step(K_FLOOD, [0; 2]), step(K_COLOR, [0; 2]), step(K_SHIFT, [3, 4]));
    assert_eq!([after(&[flood]), after(&[flood, color])], [base; 2]);
    assert_eq!([after(&[flood, off]), after(&[flood, off, color])], [bx(4, 6, 33, 24); 2]);
    assert_eq!(after(&[flood, off, color, off]), bx(7, 10, 36, 28));
    assert_eq!([(1, 0), (1, 1), (0, 2)].map(|(p, e)| after(&[flood, off, pass(p, e)])), [bx(11, -2, 40, 16); 3]);
    // ほかの元：入りの層の箱から始める
    for kind in [super::super::K_RASTER, super::super::K_BLUR, super::super::K_MERGE, super::super::K_DISP] {
        let root = step(kind, [0; 2]);
        assert_eq!([after(&[root]), after(&[root, color])], [sub, layer]);
        assert_eq!([after(&[root, off]), after(&[root, color, off])], [bx(8, 9, 12, 13); 2]);
    }
    assert_eq!(base_in(&[], &off, (Some(IN_SOURCE_GRAPHIC), 0), base), layer);
    // 折り返したタイルと端数の feOffset のあとは、入りの層の箱に戻る
    let mut half = off;
    half.frac = [3.5, 4.0];
    assert_eq!([after(&[flood, pass(0, 0)]), after(&[flood, half]), after(&[flood, half, color])], [sub, sub, layer]);
}

/// 色の段が入りを 8 ビットに置いてから通す形と、置いたあとの箱（入りの箱と印・透明を保つか・要る範囲・切る矩形の重なり）。
#[test]
fn color_steps_store_what_they_cannot_read_unrounded() {
    let (sub, c, inner) = (bx(-50, -50, 50, 50), bx(3, 0, 32, 20), bx(5, 5, 9, 9));
    let at = |c: Cover, clear: u8, need: PixelBox, clip: PixelBox| {
        let mut p = prim(K_COLOR, sub);
        (p.clear, p.place, p.crop) = (clear, corners(sub), need);
        let (place, laid) = cover(&p, c, false, (sub, clip, ALL));
        (unpacked(place), laid)
    };
    let laid = |c: Cover, clear: u8, need: PixelBox| at(c, clear, need, sub).1 == F_LAID;
    // 途中で 8 ビットに置いた値は、どこを読んでも置く
    for (clear, need) in [(0, inner), (1, inner), (0, sub), (1, sub)] {
        assert_eq!([(ALL, RAW | DONE), (c, RAW | DONE | TURNED)].map(|c| laid(c, clear, need)), [true; 2]);
        assert_eq!([(ALL, RAW), (ALL, 0)].map(|c| laid(c, clear, need)), [false; 2]);
    }
    // 空間を変えて読む段でも同じ
    let cross = |c: Cover| {
        let mut p = prim(K_COLOR, sub);
        (p.clear, p.place, p.crop) = (1, corners(sub), inner);
        cover(&p, c, true, (sub, sub, ALL)).1
    };
    assert_eq!([(ALL, RAW | DONE), (ALL, RAW), (c, 0)].map(cross), [F_LAID, 0, 0]);
    // 透明を塗る色の段：要る範囲が箱に収まらず、覆いもしないとき。透明を保つ色の段は置かない
    assert_eq!([inner, c, bx(2, 0, 32, 20), sub].map(|need| laid((c, 0), 0, need)), [false, false, true, true]);
    assert_eq!([inner, sub].map(|need| laid((c, 0), 1, need)), [false; 2]);
    let long = bx(0, 5, 40, 9);
    assert_eq!([0, WIDE_X, WIDE_Y].map(|w| laid((c, SLID | w), 0, long)), [true, false, true]);
    // 箱のある値を端数でずらしたもの：切る矩形の内で、箱の外まで読むとき
    let hem = (c, SLID | OPEN | KEPT | RIM_X0);
    assert_eq!(
        [inner, c, bx(3, 0, 33, 20), bx(3, 0, 32, 21)].map(|need| laid(hem, 1, need)),
        [false, false, true, true]
    );
    assert_eq!([c, bx(3, -9, 32, 30), bx(2, 0, 32, 20)].map(|clip| at(hem, 1, sub, clip).1), [0, F_LAID, F_LAID]);
    // 置いたあとの箱は、端数でずらした 8 ビットの画像と同じ：縁の画素まで。縁の軸が切られていなければ、覆えば丸めない
    let wide = bx(2, 0, 33, 20);
    assert_eq!(at(hem, 1, sub, sub).0, (wide, SLID | WIDE_X));
    assert_eq!(at(hem, 1, sub, bx(-50, 5, 50, 9)).0, (bx(2, 5, 33, 9), SLID | WIDE_X));
    assert_eq!(at(hem, 1, sub, bx(-50, -50, 32, 50)).0, (bx(2, 0, 32, 20), SLID));
    assert_eq!(at((c, SLID | OPEN | TORN | RIM_X0), 1, sub, sub).0, (wide, SLID));
    let both = (c, SLID | OPEN | KEPT | RIM_X0 | RIM_Y1);
    assert_eq!(at(both, 1, sub, sub).0, (bx(2, -1, 33, 21), SLID | WIDE));
    assert_eq!(at(both, 1, sub, bx(-50, 0, 50, 50)).0, (bx(2, 0, 33, 21), SLID));
    // 整数の feOffset は切る矩形を動かして重ねる。端数でずらせば自分の部分領域から
    let mut p = prim(K_SHIFT, bx(0, 0, 30, 30));
    (p.shift, p.frac) = ([4, -3], [4.0, -3.0]);
    assert_eq!(clip(&p, bx(-9, 5, 20, 90)), bx(0, 2, 24, 30));
    p.frac = [4.4, -3.0];
    assert_eq!(clip(&p, bx(-9, 5, 20, 90)), p.sub);
    let mut shift = prim(K_SHIFT, sub);
    shift.tile = c;
    let prims = [shift, prim(K_COLOR, inner)];
    assert_eq!([Some(0), Some(1), Some(2), None].map(|j| clip_in(&prims, j, 2)), [c, inner, GEOM, GEOM]);
}

/// 8 ビットに置く空間（決まった色をじかに読むなら sRGB、ほかは入りのプリミティブの空間）と、置いた値の読み直し。
#[test]
fn stored_colors_keep_the_space_of_their_input() {
    let sub = bx(0, 0, 9, 9);
    let kinds = [K_FLOOD, K_SHIFT, K_TILE, K_COLOR];
    let prims = kinds.map(|k| {
        let mut p = prim(k, sub);
        p.linear = 1;
        p
    });
    assert_eq!([0u32, 1, 2, 3].map(|j| laid_space(&prims, Some(j), 4)), {
        [0, F_LAID_LINEAR, F_LAID_LINEAR, F_LAID_LINEAR]
    });
    assert_eq!([laid_space(&[prim(K_SHIFT, sub)], Some(0), 1), laid_space(&prims, None, 4)], [0, 0]);
    // 置かなければ 0。置く空間が違えば、変えてから置く
    let code = super::super::laid_code;
    assert_eq!([code(0, 0, 1), code(1, F_LAID_LINEAR, 0)], [0, 0]);
    let c: Px = [0.4, 0.15, 0.8, 0.1];
    let store = |c: Px| color::load8(color::store8(color::premul(c)));
    let read = |from: u8, flat: u8, to: u8| super::super::placed(c, code(from, flat, to));
    let (srgb, linear) = (F_LAID, F_LAID | F_LAID_LINEAR);
    assert_eq!(read(0, srgb, 0), store(c));
    assert_eq!(read(0, srgb, 1), color::convert(store(c), 1));
    assert_eq!(read(0, linear, 1), store(color::convert(c, 1)));
    assert_eq!(read(1, srgb, 1), color::convert(store(color::convert(c, 2)), 1));
    assert_ne!(read(0, srgb, 1), read(0, linear, 1));
}

/// 地図の連鎖：置いた値を、空間を変えずに読めばそのまま、変えて読めば乗算し直してから、次の色の段に通す。
#[test]
fn laid_values_are_premultiplied_again_after_a_conversion() {
    let mut op = color::OP_IDENTITY;
    for (n, v) in [(0, 0.7), (1, 0.2), (6, 0.37), (12, 0.9)] {
        op.mat[n] = v;
    }
    let (ops, prims) = ([op], [prim(K_FLOOD, GEOM)]);
    let env = Env { prims: &prims, inputs: &[], work: &[], src: (&[], PixelBox::EMPTY), colors: &ops };
    let level = |conv: u32| super::super::Level { crop: GEOM, shift: [0; 2], tile: PixelBox::EMPTY, op: 0, conv };
    let mut turned = 0;
    for post in [0u8, 1] {
        let code = super::super::laid_code(0, F_LAID, post);
        for i in 0..200u32 {
            let c: Px = [0.9, 0.41, 0.13, 1.0].map(|v| v * (i as f32 + 3.0) / 203.0);
            let again = |c: Px| if post == 0 { c } else { color::round_trip(c) };
            // 下の段の結果を置く
            let two = [level(0), level(code)];
            let mut rd = Reader::plain(&env, super::super::VAL_EMPTY, 0, &split_slots(&mut [], u32::MAX, 0).0);
            (rd.levels, rd.map) = (&two, true);
            let low = super::super::placed(color::round_trip(color::apply(&op, c)), code);
            assert_eq!(rd.run(c, 2), color::apply(&op, again(low)), "{post} {i}");
            // 元を置く
            (rd.levels, rd.laid) = (&two[..1], code);
            let low = super::super::placed(c, code);
            assert_eq!(rd.run(c, 1), color::apply(&op, again(low)), "{post} {i}");
            // 地図でない読み手は置かない
            if post == 0 {
                rd.map = false;
                assert_eq!(rd.run(c, 1), color::apply(&op, c), "{i}");
                (rd.levels, rd.laid) = (&two, 0);
                assert_eq!(rd.run(c, 2), color::apply(&op, color::round_trip(color::apply(&op, c))), "{i}");
            }
            turned += u32::from(color::apply(&op, low) != color::apply(&op, color::round_trip(low)));
        }
    }
    assert!(turned > 20, "{turned}");
}

/// 局所の面の要る範囲のちょうどの箱：90° の回転の丸めの残りで広がらない。端数は外へ丸める。
#[test]
fn local_edges_ignore_the_rounding_of_a_turn() {
    let edge = |t: &Transform, b: PixelBox| super::super::local_edge(b, t);
    let (tiny, n) = (6.123_233_995_736_766e-17, bx(0, 0, 64, 40));
    let turn = Transform { a: tiny, b: 1.0, c: -1.0, d: tiny, e: 40.0, f: 0.0 };
    assert_eq!(edge(&turn, n), bx(0, 0, 40, 64));
    assert_ne!(super::super::local_bound(n, &turn), bx(0, 0, 40, 64));
    let half = Transform { a: 0.5, b: 0.0, c: 0.0, d: -0.5, e: 0.25, f: 0.0 };
    assert_eq!(edge(&half, bx(0, 0, 3, 4)), bx(0, -2, 2, 0));
}

/// 地図の入りの値：中身・区画はどこまでも、引き伸ばした画像は箱、読まれない番号はどこまでも。
#[test]
fn unrounded_maps_start_from_their_source() {
    let (sub, c, raw) = (bx(-50, -50, 50, 50), bx(0, 0, 30, 20), (ALL, RAW));
    let near = super::super::SAMPLE_NEAR;
    let raster = |sample: u8, place: [f64; 4], edge: u8| {
        let mut p = prim(super::super::K_RASTER, sub);
        (p.sample, p.place, p.edge) = (sample, place, edge);
        cover_in(&[p], Some(0), 1)
    };
    // 元の画素の途中で切れた画像は、どう置いても中身と同じ（等倍の画像の印も付かない）
    assert_eq!([near, super::super::SAMPLE_LINEAR].map(|s| raster(s, [9.0, 0.0, 0.0, 9.0], 1)), [raw; 2]);
    assert_eq!(raster(near, [0.0, 0.0, 9.0, 9.0], 0), (ALL, RAW | IMAGE));
    let big = (sub, WIDE | BENT);
    let mirror = (sub, WIDE | BENT | MIRRORED);
    assert_eq!([raster(near, [9.0, 0.0, 0.0, 9.0], 0), raster(near, [0.0, 9.0, 9.0, 0.0], 0)], [mirror; 2]);
    assert_eq!(raster(super::super::SAMPLE_LINEAR, [0.0, 0.0, 9.0, 9.0], 0), big);
    let mut flood = prim(K_FLOOD, sub);
    flood.place = packed((c, HOLE | SLID));
    assert_eq!(
        [cover_in(&[flood], Some(0), 1), cover_in(&[flood], Some(0), 0), cover_in(&[], None, 1)],
        [(c, HOLE | SLID), raw, raw]
    );
    // 読む箱：収まるか、印の軸の辺を両側とも覆う。途中で 8 ビットに置いた値は丸めて読む
    let reads = |k: Cover| {
        [bx(1, 1, 9, 9), bx(-1, 3, 31, 9), bx(3, -1, 9, 21), bx(-1, -1, 31, 21), bx(-1, 3, 9, 9)].map(|b| smooth(k, &b))
    };
    assert_eq!(reads((c, 0)), [true, false, false, false, false]);
    assert_eq!(reads((c, WIDE_X)), [true, true, false, true, false]);
    assert_eq!(reads((c, WIDE_Y)), [true, false, true, true, false]);
    assert_eq!(reads((c, WIDE)), [true, false, false, true, false]);
    assert_eq!([reads((ALL, RAW | DONE)), reads(raw)], [[false; 5], [true; 5]]);
    // 画像をじかに、空間を変えて読む地図は、どこまで読んでも丸めない。間に feOffset を挟めば、色の段を通した値と同じ
    let mut image = prim(super::super::K_RASTER, c);
    (image.sample, image.place) = (super::super::SAMPLE_LINEAR, [0.0, 0.0, 30.0, 20.0]);
    let mut shift = prim(K_SHIFT, sub);
    (shift.inputs, shift.place) = ([0, 1], packed((c, WIDE | BENT)));
    let read = |map: u32, linear: u8| {
        let mut p = prim(super::super::K_DISP, sub);
        (p.linear, p.frac, p.tile, p.mid) = (linear, [4.0; 2], bx(5, 5, 40, 9), sub);
        map_read(&[image, shift], &p, (Some(map), 2))
    };
    assert_eq!([read(0, 0), read(0, 1), read(1, 0), read(1, 1)], [0, 1, 0, 0]);
}

/// 描く矩形が画像を元の画素の途中で切るか：切る辺だけを、元の画素の数で見る（軸ごと・辺ごと。Chrome 159 の形）。
#[test]
fn images_are_torn_inside_a_pixel() {
    // 10 から 1 画素 2.5 で 40 画素（10〜110）
    let whole = (0.0, 200.0, 10.0, 110.0, 2.5);
    let at = |d0: f64, d1: f64| [torn([(d0, d1, 10.0, 110.0, 2.5), whole]), torn([whole, (d0, d1, 10.0, 110.0, 2.5)])];
    assert_eq!([at(0.0, 200.0), at(10.0, 110.0), at(9.7, 111.3)], [[0; 2]; 3]);
    assert_eq!([at(12.5, 110.0), at(10.0, 60.0), at(35.0, 85.0)], [[0; 2]; 3]);
    assert_eq!([at(13.0, 110.0), at(10.0, 61.0), at(12.5, 86.0), at(12.0, 85.0)], [[1; 2]; 4]);
    // 計算は f32：20 画素目の境は 60。1e-6 の違いは f32 で消え、1e-5 は残る
    assert_eq!([at(60.000001, 110.0), at(60.00001, 110.0), at(59.99999, 110.0)], [[0; 2], [1; 2], [1; 2]]);
}

/// 地図の読み方：地図の層の箱が、`in` の層の箱を ⌈|E|/2⌉ 広げた箱と出る箱の交わりにかからなければ、`in` を −E/2 動かす
/// feOffset にする。中身の層の箱は中身の箱と、それを filter の終わりまで進めた箱の和（1 つなら 2·⌈|E|/2⌉ まで届く）。
#[test]
fn maps_are_read_only_within_reach() {
    let at = |x0: i64, w: i64| bx(x0, 0, x0 + w, 40);
    let sub = bx(-100, -100, 300, 300);
    let flood = |b: PixelBox, a: f64| {
        let mut p = prim(K_FLOOD, b);
        (p.color, p.place, p.vbase) = ([0.5, 0.5, 0.5, a], corners(b), super::super::V_CONST);
        p
    };
    let disp = |n: u32, e: f64| {
        let mut p = prim(super::super::K_DISP, sub);
        (p.inputs, p.frac, p.d) = ([n, 2], [e; 2], [reach(e); 2]);
        p
    };
    let run = |mut prims: Vec<PlanPrim>, inputs: &[u32], needs: Vec<PixelBox>| {
        let base = settle(&mut prims, inputs, needs[needs.len() - 1], (at(20, 8), false), &budget()).unwrap().0;
        (prims, base)
    };
    let far = |prims: Vec<PlanPrim>, inputs: &[u32]| {
        let needs = vec![sub; prims.len()];
        run(prims, inputs, needs).0.iter().map(|p| p.kind == K_SHIFT).collect::<Vec<_>>()
    };
    // 中身（x は 20〜28）：地図の左の辺が 28 + 20 で届かなくなる
    for (x, want) in [(38, false), (47, false), (48, true), (60, true)] {
        let got = far(vec![flood(at(x, 9), 1.0), disp(0, 20.0)], &[IN_SOURCE_GRAPHIC, 0]);
        assert_eq!(got, [false, want], "{x}");
    }
    // 決まった色：箱から 10 まで。奇数の E は外へ丸める。透明な `in` は、替えても値が同じなので替えない
    for (x, a, e, want) in [
        (37, 1.0, 20.0, false),
        (38, 1.0, 20.0, true),
        (20, 0.0, 20.0, false),
        (38, 1.0, 21.0, false),
        (39, 1.0, -21.0, true),
    ] {
        let got = far(vec![flood(at(20, 8), a), flood(at(x, 9), 1.0), disp(0, e)], &[0, 1]);
        assert_eq!(got, [false, false, want], "{x} {a} {e}");
    }
    // 替えた feOffset：−E/2、入りは 1 つ、片側の届きは残す。チャンネルの欄は空ける
    let mut channels = disp(0, 9.0);
    (channels.edge, channels.keep) = (1, 2);
    let (out, _) = run(vec![flood(at(60, 9), 1.0), channels], &[IN_SOURCE_GRAPHIC, 0], vec![sub; 2]);
    let p = out[1];
    assert_eq!((p.shift, p.frac, p.inputs, p.d), ([-4, -4], [-4.5; 2], [0, 1], [reach(9.0); 2]));
    assert_eq!((p.edge, p.keep, p.aux), (0, 0, 0));
    // 透明な地図は届けば読む。出る箱の外の地図は届かない。地図の箱が、読む箱を覆えば丸めずに読む
    let two = |a: f64, tile: PixelBox| {
        let (p, _) =
            run(vec![flood(at(20, 8), 1.0), flood(at(20, 8), a), disp(0, 20.0)], &[0, 1], vec![sub, sub, tile]);
        (p[2].kind == K_SHIFT, map_read(&p, &p[2], (Some(1), 2)))
    };
    assert_eq!([two(0.0, sub).0, two(1.0, sub).0, two(1.0, at(40, 60)).0], [false, false, true]);
    assert_eq!([two(1.0, sub).1, two(1.0, at(21, 3)).1], [0, 1]);
    // 中身を置く層の箱：中身と、終わりまで進めた箱の和
    let base = |prims: Vec<PlanPrim>, inputs: &[u32]| {
        let needs = vec![sub; prims.len()];
        run(prims, inputs, needs).1
    };
    let mut shift = prim(K_SHIFT, sub);
    (shift.inputs, shift.frac, shift.shift) = ([2, 1], [70.5, 0.0], [71, 0]);
    let ends = [IN_SOURCE_GRAPHIC, IN_SOURCE_GRAPHIC, 0];
    assert_eq!(base(vec![disp(0, 20.0), shift], &ends), bx(20, -10, 109, 50));
    // 地図に色がなくても、箱が空でも、中身を置く層は広がる
    let clear = |f: PlanPrim| base(vec![f, disp(0, 20.0)], &[IN_SOURCE_GRAPHIC, 0]);
    assert_eq!([clear(flood(at(20, 9), 1.0)), clear(flood(at(20, 9), 0.0))], [bx(10, -10, 38, 50); 2]);
    assert_eq!(clear(flood(PixelBox::EMPTY, 1.0)), bx(10, -10, 38, 50));
    // 原点を決める層の箱：中身と決まった色を読む範囲との交わり。中身の外接矩形そのものは、描かれなければ入らない（filter の終わりまで進めた箱だけ）
    let floods = |src: PixelBox, x: i64| {
        let mut p = disp(0, 20.0);
        p.place = corners(at(5, 90));
        let mut prims = vec![flood(at(20, 8), 1.0), flood(at(x, 9), 1.0), p];
        settle(&mut prims, &[0, 1], sub, (src, false), &budget()).unwrap().0
    };
    assert_eq!([floods(PixelBox::EMPTY, 12), floods(PixelBox::EMPTY, 0)], [bx(12, 0, 28, 40), bx(10, 0, 28, 40)]);
    // 中身も決まった色も読まなければ、原点は 0
    let mut image = prim(super::super::K_RASTER, at(20, 8));
    (image.place, image.sample) = ([20.0, 0.0, 28.0, 40.0], super::super::SAMPLE_NEAR);
    let mut p = disp(0, 20.0);
    p.inputs = [0, 2];
    assert_eq!(base(vec![image, p], &[0, 0]), bx(1, 1, 1, 1));
    // feDisplacementMap がなければ何もしない
    assert_eq!(base(vec![shift], &ends), at(20, 8));
}

/// 木の段が決められない中身の箱：描く範囲と外接矩形の和。右だけ 1 画素多いはみ出しは除く（描く範囲の側も）。
#[test]
fn undecided_contents_use_the_drawn_box() {
    let geom = bx(0, 0, 10, 10);
    let at = |x0: i64, x1: i64| snug(bx(x0, 0, x1, 10), geom);
    assert_eq!([at(0, 11), at(-1, 12), at(2, 11)], [geom, bx(-1, 0, 11, 10), geom]);
    assert_eq!([at(0, 10), at(0, 12), at(-1, 11), at(-2, 11)].map(|b| b.x1), [10, 12, 11, 11]);
    assert_eq!([snug(PixelBox::EMPTY, geom), snug(geom, PixelBox::EMPTY)], [geom; 2]);
    // 描かれる図形の箱は、要る範囲の外へ出る辺だけを外接矩形まで広げる
    let (src, out) = (bx(10, 10, 20, 20), bx(0, 0, 40, 40));
    let to = |g: PixelBox| beyond(src, g, out);
    assert_eq!([to(PixelBox::EMPTY), to(bx(0, 0, 40, 40))], [src; 2]);
    assert_eq!([to(bx(-1, 5, 30, 30)), to(bx(5, -1, 30, 30))], [bx(-1, 10, 20, 20), bx(10, -1, 20, 20)]);
    assert_eq!([to(bx(5, 5, 41, 30)), to(bx(5, 5, 30, 41))], [bx(10, 10, 41, 20), bx(10, 10, 20, 41)]);
    assert_eq!(to(bx(-9, 12, -5, 18)), bx(-9, 10, 20, 20));
    let none = |g: PixelBox| beyond(PixelBox::EMPTY, g, out);
    assert_eq!([none(bx(-9, 2, -5, 8)), none(bx(5, 5, 30, 30))], [bx(-9, 2, -5, 8), PixelBox::EMPTY]);
    // 中身に要る範囲が出力の要る範囲より狭ければ、そこで切られたとみる（後ろの段は 5〜25 だけを出し、中身に −5〜35 を
    // 求める）。箱が決まっていれば変わらない
    let wide = bx(-100, -100, 300, 300);
    let cut = |need: PixelBox, read: PixelBox, boxes: Option<[PixelBox; 2]>| {
        let (mut p, mut o) = (prim(super::super::K_DISP, wide), prim(K_SHIFT, bx(5, 0, 25, 40)));
        (p.inputs, p.frac, p.d) = ([0, 2], [20.0, 0.0], [reach(20.0), 0]);
        content(&mut p, (boxes, false), bx(10, 10, 60, 20));
        o.inputs = [2, 1];
        let edge = super::super::OutEdge { need, local: None, read };
        let ins = [IN_SOURCE_GRAPHIC, IN_SOURCE_GRAPHIC, 0];
        super::settle(&mut [p, o], &ins, edge, (bx(10, 10, 30, 20), false), &budget()).unwrap().0
    };
    let near = bx(0, 0, 30, 40);
    let ends = |b: PixelBox| (b.x0, b.x1);
    assert_eq!([wide, near].map(|read| ends(cut(wide, read, None))), [(5, 30), (5, 35)]);
    assert_eq!(ends(cut(near, wide, None)), (5, 35));
    assert_eq!([wide, near].map(|read| ends(cut(wide, read, Some([bx(10, 10, 50, 20); 2])))), [(5, 35); 2]);
    // 左へ 90 動いて終わる filter：層の右の辺は、描く範囲の右の辺から決まる
    let sub = bx(-200, -100, 300, 300);
    let base = |src: PixelBox, boxes: Option<[PixelBox; 2]>| {
        let (mut p, mut o) = (prim(super::super::K_DISP, sub), prim(K_SHIFT, sub));
        (p.inputs, p.frac, p.d) = ([0, 2], [20.0; 2], [reach(20.0); 2]);
        content(&mut p, (boxes, false), geom);
        (o.inputs, o.shift, o.frac) = ([2, 1], [-90, 0], [-90.0, 0.0]);
        settle(&mut [p, o], &[IN_SOURCE_GRAPHIC, IN_SOURCE_GRAPHIC, 0], sub, (src, false), &budget()).unwrap().0
    };
    assert_eq!([base(bx(0, 0, 11, 10), None).x1, base(bx(0, 0, 12, 10), None).x1], [10, 12]);
    // 決まっていれば、描く範囲は見ない：数える図形の箱は進めた先だけに、描かれる図形の箱はそのまま入る
    assert_eq!(base(bx(0, 0, 99, 10), Some([bx(0, 0, 30, 10), geom])), bx(-100, -10, 10, 20));
}

/// 中身そのものの地図：SourceGraphic と、それをじかに読む、折り返さない sRGB の feTile だけ。
#[test]
fn only_plain_tiles_of_the_source_are_the_source_itself() {
    let read = |need: PixelBox, edge: u8, linear: u8, from: u32| {
        let mut p = prim(K_TILE, bx(0, 0, 9, 9));
        (p.crop, p.edge, p.linear, p.inputs) = (need, edge, linear, [0, 1]);
        own_map(&[p], &[from], 0)
    };
    let own = |edge, linear, from| read(bx(0, 0, 9, 9), edge, linear, from);
    assert!(own(2, 0, IN_SOURCE_GRAPHIC));
    assert_eq!([own(0, 0, IN_SOURCE_GRAPHIC), own(1, 0, IN_SOURCE_GRAPHIC), own(2, 1, IN_SOURCE_GRAPHIC)], [false; 3]);
    assert!(!own(2, 0, IN_SOURCE_ALPHA));
    // 要る範囲が空のタイルも同じ
    assert_eq!([0, 1].map(|linear| read(PixelBox::EMPTY, 0, linear, IN_SOURCE_GRAPHIC)), [true, false]);
    assert_eq!([IN_SOURCE_GRAPHIC, IN_SOURCE_ALPHA].map(|j| own_map(&[], &[], j)), [true, false]);
}

/// 中身をじかに読む feTile の層の箱は、折り返さなければ中身の箱のまま、折り返せば部分領域の全体。sRGB でなければどちらも部分領域。
#[test]
fn plain_tiles_of_the_source_keep_its_box() {
    let (sub, src) = (bx(0, 0, 60, 40), bx(20, 10, 30, 20));
    let zone = |pass: u8, linear: u8, from: u32| {
        let mut t = prim(K_TILE, sub);
        (t.tile, t.crop, t.pass, t.linear, t.inputs) = (sub, sub, pass, linear, [0, 1]);
        let ps = &mut [t];
        forward(ps, &[from], (src, src, true), Turn::Settle, &budget()).unwrap();
        ps[0].zone
    };
    assert_eq!(zone(1, 0, IN_SOURCE_GRAPHIC), src);
    for (pass, linear, from) in [(0, 0, IN_SOURCE_GRAPHIC), (1, 1, IN_SOURCE_GRAPHIC), (1, 0, IN_SOURCE_ALPHA)] {
        assert_eq!(zone(pass, linear, from), sub, "{pass} {linear}");
    }
}

/// 層のただ 1 つの中身は、要る範囲を、図形すべての箱を filter の終わりまで進めた箱で切る。
#[test]
fn an_only_content_is_cut_by_its_layer() {
    let at = |x0: i64, x1: i64| bx(x0, 0, x1, 40);
    let sub = bx(-100, -100, 300, 300);
    // 描かれる図形は 20〜28、数える図形は 16〜28、E = 20：進めた箱は 6〜38、地図を読む箱は切らなければ −4〜48
    let reaches = |x: i64, one: bool, wide: bool| {
        let mut f = prim(K_FLOOD, at(x, x + 1));
        f.color = [0.5, 0.5, 0.5, 1.0];
        let mut p = prim(super::super::K_DISP, sub);
        (p.inputs, p.frac) = ([0, 2], [20.0, 0.0]);
        content(&mut p, (Some([at(16, 28), at(20, 28)]), one), PixelBox::EMPTY);
        let ps = &mut [f, p];
        settle(ps, &[IN_SOURCE_GRAPHIC, 0], sub, (at(20, 28), wide), &budget()).unwrap();
        ps[1].kind == super::super::K_DISP
    };
    assert_eq!([-5, -4, 47, 48].map(|x| reaches(x, false, false)), [false, true, true, false]);
    assert_eq!([5, 6, 37, 38].map(|x| reaches(x, true, false)), [false, true, true, false]);
    // 見積もりは替えない
    assert_eq!([5, 6, 37, 38].map(|x| reaches(x, true, true)), [true; 4]);
}

/// 出る要る範囲を層の箱で切るとき、局所の面では、箱を描く先へ写した外接矩形で切って戻す（箱そのものより広い）。
#[test]
fn the_layer_is_cut_in_the_target_space() {
    use crate::geom::Transform;
    let need = bx(-50, -50, 90, 90);
    let cut = bx(10, 20, 30, 24);
    let grid = super::super::OutEdge { need, local: None, read: need };
    assert_eq!([grid.within(None), grid.within(Some(cut))], [need, cut]);
    assert_eq!(grid.within(Some(bx(80, 0, 200, 9))), bx(80, 0, 90, 9));
    // 描く先は (x − y, x + y)：箱は −14〜10 × 30〜54 へ写り、戻すと 8〜32 × 10〜34
    let r = Transform { a: 1.0, b: 1.0, c: -1.0, d: 1.0, e: 0.0, f: 0.0 };
    let inv = Transform { a: 0.5, b: -0.5, c: 0.5, d: 0.5, e: 0.0, f: 0.0 };
    let turned = super::super::OutEdge { need, local: Some([r, inv]), read: need };
    assert_eq!([turned.within(None), turned.within(Some(cut))], [bx(-50, -70, 90, 70), bx(8, 10, 32, 34)]);
    // 描く先の要る範囲でも切る：0〜10 × 30〜40
    let part = super::super::OutEdge { need: bx(0, 0, 90, 40), local: Some([r, inv]), read: need };
    assert_eq!(part.within(Some(cut)), bx(15, 10, 25, 20));
    assert!(turned.within(Some(PixelBox::EMPTY)).is_empty());
}

/// 地図が始めから届かず feOffset に替わった段も、中身を置く層の箱を決めるときは、替える前の届きだけ広げる。
#[test]
fn a_map_that_never_reaches_still_widens_the_source_layer() {
    let at = |x0: i64, x1: i64| bx(x0, 0, x1, 40);
    let sub = bx(-100, -100, 300, 300);
    let base = |own: PixelBox, never: bool| {
        let mut p = prim(super::super::K_DISP, own);
        (p.inputs, p.frac, p.d) = ([0, 2], [-20.0, 7.0], [reach(-20.0), reach(7.0)]);
        if never {
            still(&mut p);
        }
        let mut f = prim(K_FLOOD, at(22, 23));
        f.color = [0.5, 0.5, 0.5, 1.0];
        let mut q = prim(super::super::K_DISP, sub);
        (q.inputs, q.frac) = ([2, 2], [12.0, 0.0]);
        let mut prims = [p, f, q];
        settle(&mut prims, &[IN_SOURCE_GRAPHIC, IN_SOURCE_ALPHA, 0, 1], sub, (at(20, 28), false), &budget()).unwrap().0
    };
    // 20〜28 を 10 と 6、縦は 4 と 0 だけ広げる
    assert_eq!([base(sub, false), base(sub, true)], [bx(4, -4, 44, 44); 2]);
    // 替わった段の部分領域が狭ければ、そこで切る
    assert_eq!([false, true].map(|never| base(bx(-100, -100, 30, 300), never)), [bx(4, -4, 36, 44); 2]);
}

/// 透明な層は中身を置く層の箱で切られる：かからなければ、ずらしても地図は届かない。色のある層は切られない。
#[test]
fn clear_layers_are_cut_by_the_source_layer() {
    let at = |x0: i64, w: i64| bx(x0, 0, x0 + w, 40);
    let sub = bx(-100, -100, 300, 300);
    // 中身は 20〜28、E = 20：中身を置く層は 10〜38、地図を読む箱は 0〜48。地図は決まった色を `by` だけずらしたもの
    let far = |x: i64, alpha: f64, by: i64| {
        let mut f = prim(K_FLOOD, at(x, 9));
        f.color = [0.5, 0.5, 0.5, alpha];
        let mut o = prim(K_SHIFT, sub);
        (o.inputs, o.shift, o.frac) = ([0, 1], [by, 0], [by as f64, 0.0]);
        let mut p = prim(super::super::K_DISP, sub);
        (p.inputs, p.frac, p.d) = ([1, 2], [20.0; 2], [reach(20.0); 2]);
        let mut prims = [f, o, p];
        settle(&mut prims, &[0, IN_SOURCE_GRAPHIC, 1], sub, (at(20, 8), false), &budget()).unwrap();
        prims[2].kind == K_SHIFT
    };
    assert_eq!([37, 38, 47, 48].map(|x| far(x, 1.0, 0)), [false, false, false, true]);
    assert_eq!([37, 38, 47, 48].map(|x| far(x, 0.0, 0)), [false, true, true, true]);
    // 切った残り（37〜38）が動く：左へ 38 で読む箱の外（切らなければ −1〜8 で、まだかかる）
    assert_eq!([-37, -38].map(|d| [far(37, 0.0, d), far(37, 1.0, d)]), [[false, false], [true, false]]);
    // 中身を置く層の箱を決める回では空：右へ 60 動いた色は、透明なら数えない
    let base = |alpha: f64| {
        let mut f = prim(K_FLOOD, at(20, 9));
        f.color = [0.5, 0.5, 0.5, alpha];
        let mut p = prim(super::super::K_DISP, sub);
        (p.inputs, p.frac, p.d) = ([0, 2], [20.0; 2], [reach(20.0); 2]);
        let mut o = prim(K_SHIFT, sub);
        (o.inputs, o.shift, o.frac) = ([2, 1], [60, 0], [60.0, 0.0]);
        settle(&mut [f, p, o], &[IN_SOURCE_GRAPHIC, 0, 0], sub, (at(20, 8), false), &budget()).unwrap().1
    };
    assert_eq!([base(0.0), base(1.0)], [at(20, 8), at(20, 69)]);
}

/// feConvolveMatrix の箱：入りが要る範囲にかからなければ（入りに箱のない層でも）、原点を核で広げた箱。偏りがあれば（負でも）
/// 部分領域の全体。箱のない層そのものは空。
#[test]
fn empty_convolutions_keep_a_speck_at_the_origin() {
    let whole = bx(-100, -100, 300, 300);
    // 中身は 20〜28 × 0〜40、E = 20：中身を置く層は 10〜38 × −10〜50（原点は 9, −11）、地図を読む箱は 0〜48 × −20〜60
    let far = |sub: PixelBox, size: [u32; 2], target: [u32; 2], (bias, keep): (f64, u8), none: bool| {
        let mut f = prim(K_FLOOD, bx(-90, 0, -80, 40));
        f.color = [0.5, 0.5, 0.5, 1.0];
        let mut c = prim(super::super::K_CONV, sub);
        (c.inputs, c.d, c.r3, c.tile, c.edge) = ([0, 1], size, target, sub, 2);
        (c.color, c.keep) = ([bias, 0.0, 0.0, 0.0], keep);
        f.kind = if none { K_EMPTY } else { K_FLOOD };
        let mut p = prim(super::super::K_DISP, whole);
        (p.inputs, p.frac, p.d) = ([1, 2], [20.0; 2], [reach(20.0); 2]);
        let mut prims = [f, c, p];
        settle(&mut prims, &[0, IN_SOURCE_GRAPHIC, 1], whole, (bx(20, 0, 28, 40), false), &budget()).unwrap();
        prims[2].kind == K_SHIFT
    };
    let col = |x: i64| bx(x, -100, x + 1, 300);
    let row = |y: i64| bx(-100, y, 300, y + 1);
    let cols = |size, target| (4..14).filter(|&x| !far(col(x), size, target, (0.0, 0), false)).collect::<Vec<_>>();
    let rows = |size, target| (-16..-6).filter(|&y| !far(row(y), size, target, (0.0, 0), false)).collect::<Vec<_>>();
    assert_eq!(
        [cols([3, 3], [1, 1]), cols([5, 3], [0, 1]), cols([3, 5], [2, 1])],
        [vec![8, 9], vec![5, 6, 7, 8], vec![9, 10]]
    );
    assert_eq!(
        [rows([3, 3], [1, 1]), rows([5, 3], [0, 0]), rows([3, 5], [2, 4])],
        [vec![-12, -11], vec![-13, -12], vec![-11, -10, -9, -8]]
    );
    assert_eq!(
        [(0.2, 0), (-0.2, 0), (0.2, 1), (0.0, 0)].map(|b| far(col(30), [3, 3], [1, 1], b, false)),
        [false, false, true, true]
    );
    let spot = |none: bool| [8, 10].map(|x| far(col(x), [3, 3], [1, 1], (0.0, 0), none));
    assert_eq!([spot(false), spot(true)], [[false, true]; 2]);
    // 箱のない層を、ずらして地図にする
    let mut o = prim(K_SHIFT, whole);
    (o.inputs, o.shift) = ([0, 1], [0, 0]);
    let mut p = prim(super::super::K_DISP, whole);
    (p.inputs, p.frac, p.d) = ([1, 2], [20.0; 2], [reach(20.0); 2]);
    let none = |keep: u8| {
        let mut e = prim(K_EMPTY, whole);
        e.keep = keep;
        let mut prims = [e, o, p];
        settle(&mut prims, &[0, IN_SOURCE_GRAPHIC, 1], whole, (bx(20, 0, 28, 40), false), &budget()).unwrap();
        prims[2].kind == K_SHIFT
    };
    assert_eq!([none(0), none(1)], [true, false]);
}

/// `in` の箱も地図の箱と同じ決め：透明な部品も数える（中身を置く層の箱で切って）・残った入りの和（中身との重ねでも）・
/// feConvolveMatrix は中身を置く層の箱を広げる（Chrome 159 の境）。
#[test]
fn inputs_use_the_same_boxes_as_maps() {
    let at = |x0: i64, w: i64| bx(x0, 0, x0 + w, 40);
    let (sub, out) = (bx(-60, -60, 124, 100), bx(0, 0, 64, 40));
    let flood = |b: PixelBox, a: f64| {
        let mut p = prim(K_FLOOD, b);
        p.color = [0.5, 0.5, 0.5, a];
        p
    };
    let disp = |e: f64| {
        let mut p = prim(super::super::K_DISP, sub);
        (p.inputs, p.frac, p.d) = ([3, 2], [e; 2], [reach(e); 2]);
        p
    };
    // 0：部品、1：もう 1 つの部品（`kind` の入り）、2：重ね、3：地図、4：feDisplacementMap
    let far = |parts: [PlanPrim; 2], kind: (u8, u32), ins: [u32; 2], map: PlanPrim, e: f64, src: PixelBox| {
        let mut m = prim(kind.0, sub);
        (m.inputs, m.aux) = ([0, 2], kind.1);
        let mut prims = [parts[0], parts[1], m, map, disp(e)];
        prims[4].inputs = [2, 2];
        settle(&mut prims, &[ins[0], ins[1], 2, 3], out, (src, false), &budget()).unwrap();
        prims[4].kind == K_SHIFT
    };
    let (merge, blend) = ((super::super::K_MERGE, 0), (super::super::K_MIX, super::super::MIX_BLEND));
    // 中身は 30〜46、色のある部品は 12〜16、E = 24：中身を置く層は 0〜46 で、透明な部品をそこで切る。地図は 40〜43
    for k in [merge, blend] {
        let got = [24, 25, 45, 46].map(|x| {
            far([flood(at(x, 4), 0.0), flood(at(12, 4), 1.0)], k, [0, 1], flood(at(40, 3), 1.0), 24.0, at(30, 16))
        });
        assert_eq!(got, [true, false, false, true]);
    }
    // 中身（20〜32）と部品（0〜6）の重ね：残った 2 つの和で、間は含むが外（58〜61）は含まない
    let part = [flood(at(0, 6), 1.0), flood(at(0, 6), 1.0)];
    for ins in [[0, IN_SOURCE_GRAPHIC], [IN_SOURCE_GRAPHIC, 0]] {
        let got = [10, 34, 36, 58].map(|x| far(part, blend, ins, flood(at(x, 3), 1.0), 4.0, at(20, 12)));
        assert_eq!(got, [false, false, true, true]);
    }
    // 中身は 1〜9、E = 16：地図は透明（中身を置く層の箱で切る）。`in` が核を通れば、中身を置く層は部分領域の全体
    let conv = |x: i64, through: bool| {
        let mut c = prim(super::super::K_CONV, sub);
        (c.inputs, c.d, c.r3, c.tile, c.edge) = ([0, 1], [3; 2], [1; 2], sub, 2);
        let mut p = disp(16.0);
        p.inputs = [1, 2];
        let mut prims = [c, flood(at(x, 3), 0.0), p];
        let from = if through { 0 } else { IN_SOURCE_GRAPHIC };
        settle(&mut prims, &[IN_SOURCE_GRAPHIC, from, 1], out, (at(1, 8), false), &budget()).unwrap();
        prims[2].kind == K_SHIFT
    };
    assert_eq!([16, 17, 50].map(|x| conv(x, false)), [false, true, true]);
    assert_eq!([16, 17, 50].map(|x| conv(x, true)), [false; 3]);
}

/// 片方だけが中身そのもの（SourceGraphic）の重ねは、要る範囲がどちらの入りの箱にもかからず、間にあるとき、中身の層が空でなければ
/// 部分領域の全体（どちらの外を読んでも届かない）。動かした中身・SourceAlpha・片方の箱になる重ね・feMerge では、ほかの重ねと同じ
/// （Chrome 159 の境）。
#[test]
fn a_mix_with_the_source_spans_the_gap() {
    let (whole, out) = (bx(-60, -60, 124, 100), bx(0, 0, 64, 40));
    let flood = |b: PixelBox| {
        let mut p = prim(K_FLOOD, b);
        p.color = [0.5, 0.5, 0.5, 1.0];
        p
    };
    // 0・1：部品（10〜15）を 2 つに重ねた feMerge（`pair` が 1 なら読む。要る範囲にかからなければ捨てる）、2：動かした中身、3：重ね、
    // 4：`in`、5：feDisplacementMap（部分領域は x から 3）、6：後ろの feOffset（右へ 12）。中身は 40〜45
    let far = |x: i64, kind: (u8, u32), pair: [u32; 2], e: f64| {
        let (mut both, mut moved, mut mix, mut back) =
            (prim(super::super::K_MERGE, whole), prim(K_SHIFT, whole), prim(kind.0, whole), prim(K_SHIFT, whole));
        (both.inputs, moved.inputs, mix.inputs, mix.aux) = ([0, 2], [2, 1], [3, 2], kind.1);
        (back.inputs, back.frac, back.shift) = ([7, 1], [12.0, 0.0], [12, 0]);
        let mut p = prim(super::super::K_DISP, bx(x, 0, x + 3, 40));
        (p.inputs, p.frac, p.d) = ([5, 2], [e; 2], [reach(e); 2]);
        let mut prims = [flood(bx(10, 10, 15, 30)), both, moved, mix, flood(bx(0, 8, 64, 32)), p, back];
        let inputs = [0, 0, IN_SOURCE_GRAPHIC, pair[0], pair[1], 4, 3, 5];
        settle(&mut prims, &inputs, out, (bx(40, 10, 45, 30), false), &budget()).unwrap();
        prims[5].kind == K_SHIFT
    };
    let mix = |mode: u32| (super::super::K_MIX, mode);
    let kinds = [super::super::MIX_BLEND, super::super::MIX_XOR, super::super::MIX_OVER].map(mix);
    let row =
        |kind: (u8, u32), pair: [u32; 2], e: f64| [7, 8, 14, 15, 29, 30, 35, 36, 37, 38].map(|x| far(x, kind, pair, e));
    let (t, f) = (true, false);
    for part in [0, 1] {
        for pair in [[part, IN_SOURCE_GRAPHIC], [IN_SOURCE_GRAPHIC, part]] {
            for k in kinds {
                assert_eq!(row(k, pair, 4.0), [t, f, f, t, t, t, t, f, f, f], "{k:?} {pair:?}");
                assert_eq!(row(k, pair, 16.0), [t, f, f, t, t, f, f, f, f, f], "{k:?} {pair:?}");
            }
            // 和を取らないものと feMerge は、入りの箱だけ
            let merge = (super::super::K_MERGE, 0);
            assert_eq!(row(merge, pair, 16.0), [t, f, f, t, t, t, t, t, t, f]);
        }
        for own in [2, IN_SOURCE_ALPHA] {
            assert_eq!(row(kinds[0], [part, own], 16.0), [t, f, f, t, t, t, t, t, t, f]);
        }
    }
    let out = mix(super::super::MIX_OUT);
    assert_eq!(row(out, [IN_SOURCE_GRAPHIC, 0], 16.0), [t, t, t, t, t, t, t, t, t, f]);
}

/// 中身そのものの地図は、中身か決まった色を読む範囲のどれかが、中身を置く層の箱にかかれば届く（どちらも、かからなければ中身の層が
/// 空。Chrome 159 の境）。
#[test]
fn the_source_as_a_map_is_all_or_nothing() {
    let at = |x0: i64, x1: i64| bx(x0, 0, x1, 40);
    let (whole, out) = (bx(-60, -60, 124, 100), bx(0, 0, 64, 40));
    let merge = |a: u32, n: u32| {
        let mut p = prim(super::super::K_MERGE, whole);
        p.inputs = [a, n];
        p
    };
    let slide = |d: f64, a: u32| {
        let mut p = prim(K_SHIFT, whole);
        (p.inputs, p.frac, p.shift) = ([a, 1], [d, 0.0], [super::super::round_shift(d), 0]);
        p
    };
    // 0：決まった色 `f`、1：`in`（`f` を読む feMerge。`ins` の 1 つ目からの 2 つ）、2：feDisplacementMap（部分領域 `sub`、E = 14）、
    // 3：後ろの feOffset（`d`）、4：feMerge（3 と `other`）
    let far = |f: PixelBox, ins: [u32; 2], (map, other): (u32, u32), sub: PixelBox, d: f64, src: PixelBox| {
        let mut color = prim(K_FLOOD, f);
        color.color = [0.5, 0.5, 0.5, 1.0];
        let mut p = prim(super::super::K_DISP, sub);
        (p.inputs, p.frac, p.d) = ([2, 2], [14.0; 2], [reach(14.0); 2]);
        let mut prims = [color, merge(0, 2), p, slide(d, 4), merge(5, 2)];
        let inputs = [ins[0], ins[1], 1, map, 2, 3, other];
        settle(&mut prims, &inputs, out, (src, false), &budget()).unwrap();
        prims[2].kind == K_SHIFT
    };
    let (own, none) = (IN_SOURCE_GRAPHIC, (IN_SOURCE_GRAPHIC, 3));
    // `in` の色を読む範囲（出る箱を 7 広げた箱のうち、色の箱）で決まる（中身は 24〜34、色は 20〜40）
    let cut = |x: i64, d: f64, ins: [u32; 2]| far(at(20, 40), ins, none, at(x, x + 8), d, at(24, 34));
    assert_eq!(
        [(44, -9.0), (45, -9.0), (8, 9.0), (7, 9.0), (45, 0.0)].map(|(x, d)| cut(x, d, [0, 0])),
        [false, true, false, true, false]
    );
    // `in` が中身も読んでも同じ
    assert_eq!([44, 45].map(|x| cut(x, -9.0, [0, own])), [false, true]);
    // 地図の側は、出る箱のうち結果に要る範囲（中身は 50〜56、色は 20〜30）
    let need = |sub: PixelBox, d: f64| far(at(20, 30), [0, 0], none, sub, d, at(50, 56));
    assert_eq!([16.0, 17.0].map(|d| need(at(30, 64), d)), [false, true]);
    assert_eq!([25.0, 26.0].map(|d| need(whole, d)), [false, true]);
    // ほかの読み手（中身は 4〜12、色は 16〜44）：中身にかかる範囲を読めば届く。SourceAlpha の地図は箱で決まる
    let with = |map: u32, other: u32| far(at(16, 44), [0, 0], (map, other), at(30, 34), -30.0, at(4, 12));
    assert_eq!([with(own, 3), with(own, own), with(own, IN_SOURCE_ALPHA)], [true, false, false]);
    assert!(with(IN_SOURCE_ALPHA, own));
}

/// 1 周期に収まるタイルの入りは、層の箱には折り返す矩形の全体、値（値を通すだけの段の `crop`）には動かした範囲だけを求める。
#[test]
fn a_tile_that_fits_asks_for_the_moved_part() {
    let sub = bx(0, 0, 100, 40);
    let ask = |map: PixelBox| {
        let mut f = prim(K_FLOOD, sub);
        f.color = [0.5, 0.5, 0.5, 1.0];
        let (mut o, mut t) = (prim(K_SHIFT, sub), prim(K_TILE, sub));
        (o.inputs, t.inputs, t.tile) = ([0, 1], [1, 1], bx(0, 0, 20, 40));
        let mut p = prim(super::super::K_DISP, map);
        (p.inputs, p.frac, p.d) = ([2, 2], [20.0; 2], [reach(20.0); 2]);
        let mut prims = [f, o, t, p];
        settle(&mut prims, &[0, 1, 0, 2], sub, (sub, false), &budget()).unwrap();
        (prims[1].crop, prims[2].edge, prims[2].shift)
    };
    assert_eq!(ask(bx(45, 5, 55, 35)), (bx(5, 5, 15, 35), 2, [40, 0]));
    assert_eq!(ask(bx(35, 5, 45, 35)).0, bx(0, 0, 20, 40));
}

/// 入れ子：ほかの feDisplacementMap の地図としてだけ読まれるものは、読み手の読む箱だけで届くかを決める。feOffset に替わったら、
/// 読み手もその箱で決め直す。
#[test]
fn nested_maps_are_settled_from_the_reader() {
    let at = |x0: i64, w: i64| bx(x0, 0, x0 + w, 40);
    let sub = bx(-100, -100, 300, 300);
    let flood = |b: PixelBox| {
        let mut p = prim(K_FLOOD, b);
        (p.color, p.place) = ([0.5, 0.5, 0.5, 1.0], corners(b));
        p
    };
    let disp = |n: u32, e: f64| {
        let mut p = prim(super::super::K_DISP, sub);
        (p.inputs, p.frac, p.d) = ([n, 2], [e; 2], [reach(e); 2]);
        p
    };
    // 0：外の `in`（0〜20）、1：内の `in`（30〜40）、2：内の地図（x〜x + 5）、3：内の feDisplacementMap、4：外（内を地図に読む）
    let kinds = |x: i64, inner: f64, outer: f64, also: bool| {
        let mut prims = vec![flood(at(0, 20)), flood(at(30, 10)), flood(at(x, 5)), disp(0, inner), disp(2, outer)];
        let mut inputs = vec![1, 2, 0, 3];
        if also {
            // 内の結果をほかのプリミティブも読む
            let mut m = prim(super::super::K_MERGE, sub);
            m.inputs = [4, 2];
            prims.push(m);
            inputs.extend([4, 3]);
        }
        settle(&mut prims, &inputs, sub, (PixelBox::EMPTY, false), &budget()).unwrap();
        [prims[3].kind == K_SHIFT, prims[4].kind == K_SHIFT]
    };
    // 外の読む箱は 0〜20 を 10 広げた −10〜30。内の地図が 30 から先なら内は届かない（結果は 27〜37 に動いて外は届く）
    assert_eq!(kinds(29, 6.0, 20.0, false), [false, false]);
    assert_eq!(kinds(30, 6.0, 20.0, false), [true, false]);
    // 逆へ動けば（33〜43）外も届かない
    assert_eq!(kinds(30, -6.0, 20.0, false), [true, true]);
    // 間に `in` に読む feDisplacementMap を挟んでも、いちばん外の読む箱から戻した範囲で決まる。中（4）は 2 を `in` に読み、
    // 外（6）の地図になる：外の読む箱 −10〜30 を中の 3 で広げた −13〜33
    for (x, want) in [(32, false), (33, true)] {
        let mut mid = disp(3, 6.0);
        mid.inputs = [3, 2];
        let mut prims = vec![flood(at(0, 20)), flood(at(0, 60)), flood(at(x, 5)), disp(0, 10.0), mid, disp(5, 20.0)];
        settle(&mut prims, &[1, 2, 0, 3, 1, 0, 4], sub, (PixelBox::EMPTY, false), &budget()).unwrap();
        assert_eq!([prims[3].kind == K_SHIFT, prims[4].kind == K_SHIFT], [want, false], "{x}");
    }
    // ほかの読み手がいれば、内は自分の出る箱で決まる
    assert_eq!(kinds(30, 6.0, 20.0, true), [false, false]);
    // 2 つの feDisplacementMap が内を地図に読めば、読む箱の和で決まる（2 つ目の `in` は 30〜40）。書く順に依らない
    for a in [0, 1] {
        let mut merge = prim(super::super::K_MERGE, sub);
        merge.inputs = [6, 2];
        let (outer, inner) = (flood(at(30, 10)), flood(at(36, 5)));
        let mut prims = vec![
            flood(at(0, 20)),
            outer,
            inner,
            disp(0, 6.0),
            disp(2, 20.0 - 16.0 * f64::from(a)),
            disp(4, 4.0),
            merge,
        ];
        settle(&mut prims, &[1, 2, a, 3, 1 - a, 3, 4, 5], sub, (PixelBox::EMPTY, false), &budget()).unwrap();
        assert_eq!(prims[3].kind, super::super::K_DISP, "{a}");
    }
}

/// 重ねの入りは、読み手の要る範囲（地図なら [`read_box`]、`in` なら出る箱を ⌈|E|/2⌉ 広げた箱）にかからないものを捨ててから、
/// 届くかを決める。要る範囲は、間のプリミティブの後ろ向きの範囲で戻す。
#[test]
fn far_parts_of_a_merge_are_dropped() {
    let at = |x0: i64, w: i64| bx(x0, 0, x0 + w, 40);
    let sub = bx(-100, -100, 300, 300);
    let flood = |b: PixelBox| {
        let mut p = prim(K_FLOOD, b);
        (p.color, p.place) = ([0.5, 0.5, 0.5, 1.0], corners(b));
        p
    };
    // 0・1：重ねる 2 つ、2：重ね、3：間の feOffset（ずらし `d`）、4：相手、5：feDisplacementMap（相手を `in` に、重ねを地図に。
    // `flip` なら逆）
    let far = |x: [i64; 2], kind: (u8, u32), d: f64, flip: bool| {
        let (mut merge, mut shift) = (prim(kind.0, sub), prim(K_SHIFT, sub));
        (merge.inputs, merge.aux) = ([0, 2], kind.1);
        (shift.inputs, shift.frac, shift.shift) = ([2, 1], [d, 0.0], [super::super::round_shift(d), 0]);
        let mut p = prim(super::super::K_DISP, sub);
        (p.inputs, p.frac, p.d) = ([3, 2], [20.0; 2], [reach(20.0); 2]);
        let mut prims = vec![flood(at(x[0], 5)), flood(at(x[1], 5)), merge, shift, flood(at(100, 20)), p];
        let inputs = if flip { [0, 1, 2, 3, 4] } else { [0, 1, 2, 4, 3] };
        settle(&mut prims, &inputs, sub, (PixelBox::EMPTY, false), &budget()).unwrap();
        prims[5].kind == K_SHIFT
    };
    let (merge, xor) = ((super::super::K_MERGE, 0), (super::super::K_MIX, super::super::MIX_XOR));
    for k in [merge, xor] {
        // `in` は 100〜120：地図は 90〜130 を読む。左右の部品のどちらかがかかれば届く
        assert_eq!([far([20, 200], k, 0.0, false), far([20, 126], k, 0.0, false)], [true, false]);
        assert_eq!([far([85, 130], k, 0.0, false), far([86, 130], k, 0.0, false)], [true, false]);
        // 間のずらしの分だけ戻す（右へ 9 動く）
        assert_eq!([far([76, 121], k, 9.0, false), far([77, 121], k, 9.0, false)], [true, false]);
        // 端数のずらしは外へ丸めた分だけ戻す（9.4：80〜121）
        assert_eq!([far([75, 121], k, 9.4, false), far([76, 121], k, 9.4, false)], [true, false]);
        assert!(!far([75, 120], k, 9.4, false));
        // `in` の側：出る箱（部分領域の全体）を 10 広げた範囲で見るので、左右の 2 つとも残り、間の地図が届く
        assert!(!far([60, 150], k, 0.0, true));
    }
    // `in` の側で、出る箱の外の部品は捨てる
    let mut p = prim(super::super::K_DISP, bx(0, 0, 60, 40));
    (p.inputs, p.frac, p.d) = ([2, 2], [20.0; 2], [reach(20.0); 2]);
    let mut merge = prim(super::super::K_MERGE, sub);
    merge.inputs = [0, 2];
    let mut prims = vec![flood(at(0, 20)), flood(at(70, 9)), merge, flood(at(40, 9)), p];
    settle(&mut prims, &[0, 1, 2, 3], sub, (PixelBox::EMPTY, false), &budget()).unwrap();
    assert_eq!(prims[4].kind, K_SHIFT);
    prims[1] = flood(at(69, 9));
    prims[4] = p;
    settle(&mut prims, &[0, 1, 2, 3], sub, (PixelBox::EMPTY, false), &budget()).unwrap();
    assert_eq!(prims[4].kind, super::super::K_DISP);
    // 払いは [`super::super::settle_work`] と、計画の手間（[`super::super::zone_work`] 2 度）の余りまで
    let b = budget();
    prims[4] = p;
    settle(&mut prims, &[0, 1, 2, 3], sub, (PixelBox::EMPTY, false), &b).unwrap();
    let spare = cost::FILTER_ZONE * (6 * 5 + 3 * 4);
    assert!(b.work() <= super::super::settle_work(true, 5, 4) + spare, "{}", b.work());
    // 見積もりでは、届かなくても替えない
    let mut prims = vec![flood(at(0, 20)), flood(at(200, 9)), p];
    settle(&mut prims, &[0, 1, 0, 1], sub, (PixelBox::EMPTY, true), &budget()).unwrap();
    assert_eq!(prims[2].kind, super::super::K_DISP);
}

/// 入りに要る範囲は Chrome の境（[`Back::Bound`]）：影は端数を外へ丸めるだけで、計画の読む範囲（[`Back::Sub`]）の余白はない。
#[test]
fn wants_follow_the_bound_of_chrome() {
    let need = bx(90, 0, 130, 40);
    let mut p = prim(super::super::K_SHADOW, bx(-100, -100, 300, 300));
    (p.inputs, p.frac, p.shift) = ([0, 1], [9.4, 0.0], [9, 0]);
    let b = need_behind(&p, need, &budget()).unwrap();
    assert_eq!((b.x0, b.x1), (80, 121));
}

/// 片方の入りをそのまま返す arithmetic は、その入りを通すだけの feOffset になる（係数ごとに 1/4096 までの違いは同じとみる）。
/// feDisplacementMap のある filter だけ。
#[test]
fn identity_arithmetic_passes_its_input() {
    let arith = |k: [f64; 4]| {
        let mut p = prim(super::super::K_MIX, bx(0, 0, 60, 40));
        (p.aux, p.color, p.inputs) = (super::super::MIX_ARITHMETIC, k, [4, 2]);
        p
    };
    // 替わったなら、入り（中身の番号）の始まり。値を残さない
    let to = |mut p: PlanPrim| {
        mix_through(&mut p);
        (p.kind == K_SHIFT).then(|| {
            assert_eq!((p.aux, p.color, p.shift, p.frac, p.inputs[1]), (0, [0.0; 4], [0; 2], [0.0; 2], 1));
            p.inputs[0]
        })
    };
    let step = 1.0 / 4096.0;
    assert_eq!([to(arith([0.0, 1.0, 0.0, 0.0])), to(arith([0.0, 0.0, 1.0, 0.0]))], [Some(4), Some(5)]);
    for i in 0..4 {
        for (sign, more, want) in [(1.0, 0.0, Some(4)), (-1.0, 0.0, Some(4)), (1.0, 1e-9, None), (-1.0, 1e-9, None)] {
            let mut k = [0.0, 1.0, 0.0, 0.0];
            k[i] += sign * (step + more);
            assert_eq!(to(arith(k)), want, "{k:?}");
        }
    }
    let rest = [[1.0, 0.0, 0.0, 0.0], [0.0; 4], [0.0, 1.0, 1.0, 0.0], [0.0, -1.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    assert_eq!(rest.map(|k| to(arith(k))), [None; 5]);
    let mut over = arith([0.0, 1.0, 0.0, 0.0]);
    over.aux = super::super::MIX_OVER;
    assert_eq!(to(over), None);
    // filter の中で：feDisplacementMap がなければ替えない
    for (maps, want) in [(true, K_SHIFT), (false, super::super::K_MIX)] {
        let mut p = prim(if maps { super::super::K_DISP } else { K_SHIFT }, bx(0, 0, 60, 40));
        (p.inputs, p.frac, p.d) = ([2, if maps { 2 } else { 1 }], [20.0; 2], [reach(20.0); 2]);
        let mut mix = arith([0.0, 1.0, 0.0, 0.0]);
        mix.inputs = [0, 2];
        let mut prims = vec![mix, p];
        let src = bx(0, 0, 60, 40);
        settle(&mut prims, &[IN_SOURCE_GRAPHIC, IN_SOURCE_ALPHA, 0, 0], src, (src, false), &budget()).unwrap();
        assert_eq!(prims[0].kind, want);
    }
}

/// 試験の乱数（xorshift）。
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: u64) -> i64 {
        (self.next() % n) as i64
    }
}

fn inside(b: &PixelBox, (x, y): (i64, i64)) -> bool {
    x >= b.x0 && x < b.x1 && y >= b.y0 && y < b.y1
}

/// 出る画素の読む画素は、どのチャンネルの値（0〜1 と、f32 の割り算が 1 をわずかに超える分）・位置・原点でも、[`reads`] の箱の内。
/// 逆に、`in` の箱を読む出る画素は [`spreads`] の箱の内。地図はちょうど出る箱だけを読む。
#[test]
fn reads_and_spreads_cover_every_source() {
    // Chrome の境では ⌈|E|/2⌉ ちょうど（feOffset に替えたものも同じ）。計画の読む範囲は届き
    let b = bx(0, 0, 10, 10);
    let mut p = prim(super::super::K_DISP, GEOM);
    (p.frac, p.d) = ([5.0, -4.0], [reach(5.0), reach(-4.0)]);
    let all = |p: &PlanPrim| [Back::Bound, Back::Paint, Back::Sub].map(|m| reads(p, b, 0, m));
    let want = [bx(-3, -2, 13, 12), bx(-3, -2, 13, 12), bx(-3, -3, 13, 13)];
    assert_eq!(all(&p), want);
    still(&mut p);
    assert_eq!(all(&p), want);
    let mut r = Rng(0x9e37_79b9_7f4a_7c15);
    let top = f32::from_bits(1.0f32.to_bits() + 1);
    for _ in 0..60_000 {
        let mag = [4u64, 60, 3000, 1 << 21][r.below(4) as usize];
        let e = [0, 1].map(|_| f64::from((r.below(2 * mag * 16) - (mag * 16) as i64) as f32 / 16.0));
        let mut p = PRIM_ZERO;
        p.kind = super::super::K_DISP;
        (p.frac, p.d) = (e, e.map(reach));
        // 位置と原点：近くと、箱の座標の端（位置は箱の内、原点は [`origin`] の頭打ちまで。和は 2²³ 未満）
        let wide = r.below(2) == 0;
        let span = if wide { 2 * super::super::BOX as u64 } else { 6000 };
        let edge = |v: i64, top: i64, r: &mut Rng| if wide && r.below(4) == 0 { top } else { v };
        let [x, y] = [0, 1].map(|_| {
            let v = r.below(span) - span as i64 / 2;
            edge(v, span as i64 / 2 - 1, &mut r)
        });
        let c = [0, 1].map(|_| match r.below(4) {
            0 => 0.0,
            1 => top,
            2 => 1.0,
            _ => f32::from(r.below(256) as u8) * INV255,
        });
        let k = [0, 1, 2, 3].map(|_| {
            let v = if wide { r.below(span / 2) } else { r.below(5000) - 1000 };
            edge(v, span as i64 / 2, &mut r)
        });
        let q = (source(x, c[0], e[0] as f32, (k[0], k[2])), source(y, c[1], e[1] as f32, (k[1], k[3])));
        let one = PixelBox { x0: x, y0: y, x1: x + 1, y1: y + 1 };
        assert!(inside(&reads(&p, one, 0, Back::Zone), q), "{e:?} {c:?} ({x}, {y}) → {q:?}");
        let from = PixelBox { x0: q.0, y0: q.1, x1: q.0 + 1, y1: q.1 + 1 };
        assert!(inside(&spreads(&p, from, PixelBox::EMPTY), (x, y)), "{e:?} {c:?}");
        assert_eq!(reads(&p, one, 1, Back::Zone), one);
    }
    // 途方もない大きさの届きは頭打ち（箱の座標の幅より大きい）
    assert_eq!(reach(f64::from(f32::MAX)), REACH_CAP as u32);
    assert_eq!([0.0, 1.0, 2.0, -2.0, 5.0].map(reach), [1, 1, 2, 2, 3]);
}

/// 画素 1 つの手間は、大きさにも値にも依らず、中止を見る間隔の内。
#[test]
fn pixel_work_is_small() {
    let (a, b) = pixel_work(4, 4);
    assert_eq!((a, b), (4 + cost::DISP_PIXEL, 4 + cost::FILTER_PUT));
    assert!(a + b < crate::budget::CANCEL_INTERVAL);
    assert_eq!(pixel_work(u64::MAX, u64::MAX), (u64::MAX, u64::MAX));
}
