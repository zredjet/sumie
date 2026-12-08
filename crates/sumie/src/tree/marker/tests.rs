#![allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::indexing_slicing)]

use super::*;

fn verts_of(d: &str) -> Vec<(f64, f64, f64, u8)> {
    let b = crate::budget::Budget::new(crate::error::Stage::Plan, u64::MAX, u64::MAX, &crate::cancel::Never);
    let mut verbs = crate::mem::MVec::new(&b);
    let mut coords = crate::mem::MVec::new(&b);
    {
        let mut w = crate::geom::PathWriter::new(&mut verbs, &mut coords);
        crate::values::path::path_data(d.as_bytes(), &mut w, &b).unwrap();
    }
    let path = PathRef { verbs: verbs.as_slice(), coords: coords.as_slice() };
    let mut out = MVec::new(&b);
    vertices(path, &mut out, &b).unwrap();
    out.as_slice().iter().map(|v| (v.x, v.y, (v.angle * 1000.0).round() / 1000.0, v.kinds)).collect()
}

/// 頂点：部分パスの始め・区間の終わり・閉じる区間の終わり。閉じた部分パスの頭と尻は閉じる区間と最初の区間の二等分、z のあとの
/// 暗黙の頭は頂点にしない、部分パスの始めの移動は出の向きだけ、長さ 0 の区間の向きは 0（Chrome と同じ。C5 の照らし）。
#[test]
fn vertices_follow_chrome() {
    let s = VERTEX_START;
    let m = VERTEX_MID;
    let e = VERTEX_END;
    assert_eq!(
        verts_of("M20 20L80 20L50 80zL90 90"),
        [
            (20.0, 20.0, -58.283, s),
            (80.0, 20.0, 58.283, m),
            (50.0, 80.0, 180.0, m),
            (20.0, 20.0, -58.283, m),
            (90.0, 90.0, 45.0, e)
        ]
    );
    assert_eq!(
        verts_of("M10 20L40 20L40 50M60 50L90 50L90 80"),
        [
            (10.0, 20.0, 0.0, s),
            (40.0, 20.0, 45.0, m),
            (40.0, 50.0, 90.0, m),
            (60.0, 50.0, 0.0, m),
            (90.0, 50.0, 45.0, m),
            (90.0, 80.0, 90.0, e)
        ]
    );
    assert_eq!(
        verts_of("M10 50L10 50L50 20L50 20L90 50"),
        [
            (10.0, 50.0, 0.0, s),
            (10.0, 50.0, -18.435, m),
            (50.0, 20.0, -18.435, m),
            (50.0, 20.0, 18.435, m),
            (90.0, 50.0, 36.87, e)
        ]
    );
    // 閉じる区間が続く：長さ 0 の閉じる区間の向きは最初の区間の向き、閉じた頂点の出は次の閉じる区間の向き（Chrome と同じ）
    assert_eq!(
        verts_of("M50 160L100 50L150 160ZZZ"),
        [
            (50.0, 160.0, -65.556, s),
            (100.0, 50.0, 0.0, m),
            (150.0, 160.0, 122.778, m),
            (50.0, 160.0, 237.222, m),
            (50.0, 160.0, -65.556, m),
            (50.0, 160.0, -65.556, e)
        ]
    );
    // ちょうど正反対の向きの二等分：出から見た入りの差を [−180°, 180°) に畳む（入りの向きから −90°。中の頂点も閉じた部分パスの
    // 頭と尻も同じ。Chrome と同じ：C5 の 1 回目のレビュー）
    assert_eq!(
        verts_of("M30 100L170 100Z"),
        [(30.0, 100.0, 90.0, s), (170.0, 100.0, 270.0, m), (30.0, 100.0, 90.0, e)]
    );
    assert_eq!(verts_of("M40 155C95 140 100 105 100 40C100 105 105 140 160 160")[1].2, 180.0);
    assert_eq!(verts_of("M140 100L100 100L140 100")[1].2, 90.0);
    assert_eq!(verts_of("M50 5L50 50L50 5")[1].2, 0.0);
    assert_eq!(verts_of("M100 100L60 100Z")[0].2, 270.0);
    // 軸でない向き：Chrome は角を f32 の度で持つので、差が半周をわずかに超えるかで決まる（照らしの 72 件と同じ）
    assert_eq!(verts_of("M80 90L100 100L80 90")[1].2, 116.565);
    assert_eq!(verts_of("M90 80L100 100L90 80")[1].2, -26.565);
    // 明示の M で始める次の部分パスは頂点（閉じた点と違う点も、同じ点も・相対の m0 0 も。暗黙の頭だけが頂点でない。Chrome と
    // 同じ。C5 の 2 回目のレビュー）
    assert_eq!(verts_of("M0 0L10 0zM5 5L5 9").len(), 5);
    let v = verts_of("M20 20L80 20L50 80ZM20 20L90 90");
    assert_eq!(v.len(), 6);
    assert_eq!((v[4], v[5]), ((20.0, 20.0, 45.0, m), (90.0, 90.0, 45.0, e)));
    assert_eq!(verts_of("M20 20L80 20L50 80ZM20 20")[4], (20.0, 20.0, 0.0, e));
    assert_eq!(verts_of("M20 20L80 20L50 80zm0 0l60 60").len(), 6);
    assert_eq!(verts_of("M20 20L80 20L50 80Zl60 60").len(), 5);
    // 暗黙の頭は新しい部分パスの記録を始めない：あとの Z のたびに頭の向きを元の最初の区間との二等分で決め直し、閉じた頂点の
    // 出と長さ 0 の閉じる区間も元の最初の区間（Chrome と同じ。C5 の 3 回目のレビュー）
    let ends = |d: &str| {
        let v = verts_of(d);
        (v[0].2, v[v.len() - 1].2)
    };
    assert_eq!(ends("M60 60L120 60L90 120ZL60 120Z"), (-45.0, -45.0));
    assert_eq!(ends("M60 60L120 60L90 120ZL60 120L30 90Z"), (-22.5, -22.5));
    assert_eq!(ends("M60 60L120 60L90 120ZL60 120ZL30 90Z"), (-22.5, -22.5));
    assert_eq!(verts_of("M60 60L120 60L90 120ZL60 120ZL30 90Z")[5].2, -45.0);
    assert_eq!(ends("M60 60L120 60L90 120ZL60 120L60 60Z"), (0.0, 0.0));
    assert_eq!(verts_of("M60 60L120 60L90 120ZL60 120L60 60Z")[5].2, -45.0);
    // 区間の続かない移動の頂点は前の点（最初は原点）からの向き、頂点が 1 つなら終わりだけ（Chrome と同じ。C5 の 1 回目のレビュー）
    assert_eq!(verts_of("M100 100"), [(100.0, 100.0, 45.0, e)]);
    assert_eq!(verts_of("M40 40M60 60"), [(40.0, 40.0, 45.0, s), (60.0, 60.0, 45.0, e)]);
    assert_eq!(verts_of("M60 100L100 100M100 40")[2], (100.0, 40.0, -90.0, e));
    assert_eq!(
        verts_of("M60 100M100 100L140 140"),
        [(60.0, 100.0, 59.036, s), (100.0, 100.0, 45.0, m), (140.0, 140.0, 45.0, e)]
    );
    // 曲線は制御点の向き、弧は分けない
    assert_eq!(verts_of("M1 1L1 1").first().map(|v| v.3), Some(s));
    assert_eq!(verts_of("M0 0C0 10 10 10 10 0"), [(0.0, 0.0, 90.0, s), (10.0, 0.0, -90.0, e)]);
    assert_eq!(verts_of("M0 0A10 10 0 0 1 20 0").len(), 2);
    assert_eq!(verts_of("M0 0A10 10 0 0 1 20 0")[0].2, -90.0);
}

/// 二等分の向きは f32 の値（Chrome 158 と同じ。入りと出の向きの f32 の値の和の半分を 1 度だけ f32 に丸める。E2a の 3 回目の
/// レビュー）：中の頂点と閉じた部分パスの頭と尻。和の半分が f32 で表せない形（f64 のままなら別の値になる）を含む。
#[test]
fn bisectors_are_rounded_to_f32() {
    let b = crate::budget::Budget::new(crate::error::Stage::Plan, u64::MAX, u64::MAX, &crate::cancel::Never);
    let angles = |d: &str| -> Vec<f64> {
        let (mut verbs, mut coords) = (crate::mem::MVec::new(&b), crate::mem::MVec::new(&b));
        {
            let mut w = crate::geom::PathWriter::new(&mut verbs, &mut coords);
            crate::values::path::path_data(d.as_bytes(), &mut w, &b).unwrap();
        }
        let mut out = MVec::new(&b);
        vertices(PathRef { verbs: verbs.as_slice(), coords: coords.as_slice() }, &mut out, &b).unwrap();
        out.as_slice().iter().map(|v| v.angle).collect()
    };
    let mut inexact = 0;
    for (d, at) in [
        ("M-7 -7L0 0L5 1", 1),
        ("M1 -1L0 0L-3 -7", 1),
        ("M9 0L0 0L-9 7", 1),
        ("M4 -4L0 0L-6 -4", 1),
        ("M35 15L32 20L37 23", 1),
        ("M34 29L32 20L41 18", 1),
        ("M0 0L-5 9L-5 4Z", 0),
        ("M0 0L-8 -4L-1 -4Z", 0),
        ("M0 0L3 -2L5 -1Z", 3),
    ] {
        let got = angles(d);
        for &a in &got {
            assert_eq!(a, f64::from(a as f32), "{d}");
        }
        // 入りと出の向き（f32 の値）の和の半分
        let (ends, mid) = (angles(&d.replace('Z', "")), got[at]);
        let exact = if at == 1 && !d.ends_with('Z') {
            let (i, o) = (ends[0], ends[2]);
            let i = if i - o > 180.0 || i - o <= -180.0 { i + 360.0 } else { i };
            (i + o) / 2.0
        } else {
            mid
        };
        assert_eq!(mid, f64::from(exact as f32), "{d}");
        inexact += usize::from(mid != exact);
    }
    assert!(inexact >= 2, "{inexact}");
}

/// 頂点の変形：orient の角度・auto・auto-start-reverse（始めだけ半周）と markerUnits の倍率。
#[test]
fn vertex_transforms() {
    let rec = MarkerRec {
        content: Transform { e: -5.0, f: -5.0, ..Transform::IDENTITY },
        angle: 90.0,
        template: 0,
        node: 0,
        orient: ORIENT_ANGLE,
        stroke_units: 1,
        ok: 1,
        pad: [0; 5],
    };
    let v = Vertex { x: 10.0, y: 20.0, angle: 0.0, kinds: VERTEX_START, pad: [0; 7] };
    let t = vertex_transform(&rec, &v, VERTEX_START, 2.0);
    let p = t.apply(Point::new(6.0, 5.0));
    assert!((p.x - 10.0).abs() < 1e-12 && (p.y - 22.0).abs() < 1e-12, "{p:?}");
    let auto = MarkerRec { orient: ORIENT_AUTO_REVERSE, ..rec };
    let p = vertex_transform(&auto, &v, VERTEX_START, 1.0).apply(Point::new(6.0, 5.0));
    assert!((p.x - 9.0).abs() < 1e-12 && (p.y - 20.0).abs() < 1e-12, "{p:?}");
    let p = vertex_transform(&auto, &v, VERTEX_END, 1.0).apply(Point::new(6.0, 5.0));
    assert!((p.x - 11.0).abs() < 1e-12 && (p.y - 20.0).abs() < 1e-12, "{p:?}");
}
