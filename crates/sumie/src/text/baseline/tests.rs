//! 基準線のずれの試験：Chrome 159 で測った値・式を 1 行ずつ書き下した素朴な計算との突き合わせ・端の値。

#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::indexing_slicing,
    clippy::float_cmp,
    clippy::arithmetic_side_effects
)]

use sumie_testkit::chacha::ChaCha;

use super::*;

const KINDS: [Baseline; 7] = [
    Baseline::Alphabetic,
    Baseline::Middle,
    Baseline::Central,
    Baseline::Hanging,
    Baseline::Mathematical,
    Baseline::Top,
    Baseline::Bottom,
];

/// 横書きの線の高さを升の数で：字の箱の上の端（`y` ＋ ずれ − 上の高さ）を 0 の側へ切り捨て、上の高さと、丸めて動く量を足し戻す。
fn naive_line(e: &Extents, shift: i64, snap: i64, y: f64) -> f64 {
    let top = (y * 64.0 + shift as f64 - e.up() * 64.0) as i64;
    (top + snap) as f64 / 64.0 + e.up()
}

fn placing(text: Baseline, own: Option<Baseline>, align: Option<Baseline>, shifts: f64, snapped: bool) -> Placing {
    Placing { text, own, align, usual: Baseline::Alphabetic, shifts: Shifts::NONE.with(shifts), snapped }
}

/// Helvetica 40 px（上 31・下 9）の形：高さの 7 つの式。
#[test]
fn drops_by_kind() {
    let e = Extents::new(31.0, 9.0, 21.0, 40.0);
    let drops = KINDS.map(|k| e.drop(k));
    assert_eq!(drops, [0.0, 10.5, 11.0, 31.0 * 0.8, 15.5, 31.0, -9.0]);
    assert_eq!((e.shift_of(Shift::Sub), e.shift_of(Shift::Super)), (20.0, -20.0));
    // 上下の和が奇数でも、半分は丸めない
    assert_eq!(Extents::new(15.0, 4.0, 9.0, 19.0).shift_of(Shift::Sub), 9.5);
    let len = |len, scale| e.shift_of(Shift::Length { len, scale });
    assert_eq!((len(2.25, 1.0), len(-4.0, 1.5)), (-2.25, 6.0));
}

/// % は四捨五入した文字の大きさに対する割合（7.3 px の 50% は 3.5、倍率 2 なら 14.6 → 15 px の 50% で 7.5 px）。長さは四捨五入しない。
#[test]
fn percent_uses_the_rounded_size() {
    for (size, scale, want) in [(7.3, 1.0, 3.5), (7.3, 2.0, 7.5), (7.5, 1.0, 4.0), (7.49, 1.0, 3.5)] {
        // 上下の高さと `central` の大きさ（`font-size-adjust` の調整の後）には依らない
        let e = Extents::new(6.0, 2.0, 4.0, 99.0);
        let px = screen_px(size, scale);
        assert_eq!(e.shift_of(Shift::Percent { percent: 50.0, px, scale }), -want, "{size} × {scale}");
        assert_eq!(e.shift_of(Shift::Percent { percent: -100.0, px, scale }), 2.0 * want);
    }
}

/// 文字の大きさは、f32 に丸めてから f32 で掛ける。
#[test]
fn screen_px_is_single_precision() {
    assert_eq!(screen_px(16.1, 1.0), f64::from(16.1f32));
    assert_eq!(screen_px(16.1, 1.1), f64::from(16.1f32 * 1.1f32));
    assert_ne!(screen_px(16.1, 1.1), 16.1 * 1.1);
    for bad in [f64::NAN, f64::INFINITY, -1e300, 1e300] {
        assert!(screen_px(bad, 1e300).is_finite() && screen_px(1e300, bad).is_finite());
    }
}

/// 画面の px は、f32 どうしを掛けて f32 に丸めたもの（Chrome 159 で、答えの分かれる位置 82 例・ずれ 200 例の外れ 0）。
#[test]
fn screen_values_are_single_precision() {
    let mut rng = ChaCha::from_u64(0x51f2);
    let e = Extents::new(6.0, 2.0, 4.0, 99.0);
    for _ in 0..5000 {
        let v = (rng.below(20000) as f64 - 10000.0) / 100.0;
        let scale = f64::from(1 + rng.below(40) as u32) / 10.0;
        let want = f64::from(v as f32 * scale as f32);
        assert_eq!(screen_px(v, scale), want, "{v} {scale}");
        assert_eq!(e.shift_of(Shift::Length { len: v, scale }), -want, "{v} {scale}");
    }
    // f64 の積は、上は 31.5 に届かず、下は 58.5 ちょうど。点線の行はここで 1 px 分かれる
    assert_eq!(screen_px(45.0, 0.7), 31.5);
    assert!(screen_px(45.0, 1.3) < 58.5);
    // 倍率だけが f32 でも合わない（25.999…）
    assert_eq!(screen_px(20.0, single(1.3)), 26.0);
    // `em` は、f64 で掛けてから丸める（0.59 を先に丸めると 29.5 に届かない）
    assert_eq!(screen_px(0.59 * 50.0, 1.0), 29.5);
}

/// % のずれは、全部を f32 で計算したものと同じ（ユーザー単位の大きさ → 割合 → 画面の px）。x の高さは、先に掛けたものと同じ。
#[test]
fn percent_is_single_precision_all_the_way() {
    let e = Extents::new(6.0, 2.0, 4.0, 99.0);
    let mut rng = ChaCha::from_u64(0x9e7c);
    for _ in 0..5000 {
        let percent = rng.below(1600) as f64 / 8.0 - 100.0;
        let scale = [1.0, 1.5, 0.75, 1.1, 1.25, 3.0][rng.below(6) as usize];
        let px = 6.0 + rng.below(4000) as f64 / 40.0;
        let want = (half_up(px) as f32 / scale as f32) * percent as f32 / 100.0f32 * scale as f32;
        assert_eq!(e.shift_of(Shift::Percent { percent, px, scale }), -f64::from(want), "{percent}% {px} {scale}");
        let top = rng.below(2000) as f64;
        assert_eq!(x_height(Some(top), 0.0, 0.0, 2000.0, px), top * px / 2000.0);
    }
}

/// 縦書きの `alignment-baseline`：`dominant-baseline` をどこにも書いていなければ、既定の `central` の高さは消えて、書いた値の高さだけ動く
/// （`refute1-value/last.py`）。
#[test]
fn alignment_replaces_the_usual_baseline() {
    let e = Extents::new(18.0, 4.0, 10.0, 20.0);
    let of =
        |text, own, usual| Placing { usual, ..placing(text, own, Some(Baseline::Middle), 0.0, false) }.settle(&e).at;
    let (plain, central) = (Baseline::Alphabetic, Baseline::Central);
    assert_eq!(of(central, None, central), 5.0);
    assert_eq!(of(plain, None, central), 5.0 - 7.0);
    assert_eq!(of(central, Some(plain), central), 5.0);
    // 横書きの既定は高さ 0
    assert_eq!(of(central, None, plain), 12.0);
}

/// `font-size-adjust`（Arial 24 px・0.8 ＝ 37.02 px）の 100% のずれは、調整の前の 24 px（`m6-d1/refute1-size/`）。
#[test]
fn percent_ignores_the_adjusted_size() {
    let e = Extents::new(34.0, 8.0, 19.2, 37.02);
    assert_eq!(e.shift_of(Shift::Percent { percent: 100.0, px: screen_px(24.0, 1.0), scale: 1.0 }), -24.0);
}

/// `x` の高さの取り方の順（字形 → `OS/2` → 上の高さの 2/3）。
#[test]
fn x_height_order() {
    assert_eq!(x_height(Some(0.432), 0.5, 0.8, 1.0, 200.0), 86.4);
    // 空の字形は 0（`OS/2` へ進まない）
    assert_eq!(x_height(Some(0.0), 0.5, 0.8, 1.0, 200.0), 0.0);
    assert_eq!(x_height(None, 0.3, 0.8, 1.0, 200.0), 60.0);
    // 丸める前の上の高さ：0.6 × 200 ＝ 120 の 2/3
    assert!((x_height(None, 0.0, 0.6, 1.0, 200.0) - 80.0).abs() < 1e-12);
    assert!((x_height(None, 0.0, 0.933_625, 1.0, 12.0) - 7.469).abs() < 1e-12);
}

/// 丸めは `tspan` の中だけ、ちょうど .5 は下へ。A − D が奇数の `central` の字は、半 px 下がる。
#[test]
fn nudge_rounds_down_and_only_inside() {
    let e = Extents::new(10.0, 3.0, 7.0, 13.0);
    let at = |shifts, snapped| placing(Baseline::Central, None, None, shifts, snapped).settle(&e);
    // 線の高さは `y` ＝ 40 で見る（箱の上の端が正の側にある）
    let look = |p: Placed| (p.at, p.nudge, p.line_y(40.0) - 40.0);
    assert_eq!(look(at(0.0, false)), (3.5, 0.0, 3.5));
    assert_eq!(look(at(0.0, true)), (3.5, 0.5, 4.0));
    // 上へ 2.3 px：1.2 → 1
    let up = at(-2.3, true);
    assert_eq!((up.at, up.line_y(40.0)), (1.2000000000000002, 41.0));
    assert!((up.at + up.nudge - 1.0).abs() < 1e-15);
    // `text` の直下の字の線は、丸めずに升に載るだけ（2.3 は 147/64 へ切り捨て）
    assert_eq!((at(-2.3, false).nudge, at(-2.3, false).line_y(40.0)), (0.0, 43.5 - 147.0 / 64.0));
    // 負の .5 も下へ（−3.5 → −3）
    let e = Extents::new(3.0, 10.0, 7.0, 13.0);
    let p = placing(Baseline::Central, None, None, 0.0, true).settle(&e);
    assert_eq!((p.at, p.nudge), (-3.5, 0.5));
    // 要素自身の値は丸めない：`text` が既定なら、箱のずれは 0 のまま
    let p = placing(Baseline::Alphabetic, Some(Baseline::Central), None, 0.0, true).settle(&e);
    assert_eq!((p.at, p.nudge), (-3.5, 0.0));
}

/// 線が乗る高さは、`y` を 1/64 px へ（0 の側へ）切り捨て、ずれは部分ごとに升に載せる（`m6-d1/frac.py`：実線の縁の濃さ 400 例で外れ 0）。
#[test]
fn lines_sit_on_the_grid() {
    let e = Extents::new(16.0, 4.0, 2.0 * 5.33, 20.0);
    let p = placing(Baseline::Middle, None, None, 0.0, false).settle(&e);
    assert_eq!((p.at, p.line_y(60.0)), (5.33, 60.0 + 341.0 / 64.0));
    assert_eq!(p.line_y(60.999), 60.0 + (63.0 + 341.0) / 64.0);
    assert_eq!(p.line_y(-60.999), -60.0 - 63.0 / 64.0 + 341.0 / 64.0);
    // 要素自身の値と `text` の値は、別々に載せる
    let e = Extents::new(13.0, 4.0, 2.0 * 4.49, 17.0);
    let p = placing(Baseline::Middle, Some(Baseline::Hanging), None, 0.0, true).settle(&e);
    assert_eq!(p.line_y(0.0), 4.0 + (666.0 - 287.0) / 64.0);
    assert!((p.at - 10.4).abs() < 1e-12 && (p.at + p.nudge - p.line_y(0.0)).abs() < 1e-12);
}

/// 字の箱が座標の負の側に出る字では、切り捨ての向きが逆になる（Arial の下線を平行移動した `g` の中で測った、点線の行。
/// `m6-d1/review1-value/row1.py`・`grid4.py`）。
#[test]
fn the_box_corner_is_cut_toward_zero() {
    let plain = |up, y: f64| {
        let e = Extents::new(up, 3.0, 6.0, 12.0);
        placing(Baseline::Alphabetic, None, None, 0.0, false).settle(&e).line_y(y)
    };
    // 12 px（上 11）の y ＝ 8.4：−2.6 → −2.59375
    assert_eq!(plain(11.0, 8.4), 11.0 - 166.0 / 64.0);
    assert_eq!(plain(11.0, 2.4), 11.0 - 550.0 / 64.0);
    assert_eq!(plain(9.0, 3.49), 9.0 - 352.0 / 64.0);
    // 箱が正の側なら、`y` を切り捨てるのと同じ
    assert_eq!(plain(11.0, 20.4), 20.0 + 25.0 / 64.0);
    // 縦書きは、箱の左の端（x − ずれ − 下の高さ）
    let e = Extents::new(16.0, 4.0, 10.0, 20.0);
    let p = placing(Baseline::Central, None, None, 0.0, false).settle(&e);
    assert_eq!(p.line_x(30.4), 24.0 + 25.0 / 64.0);
    assert_eq!(p.line_x(3.3), 4.0 - 428.0 / 64.0);
}

/// 基準線の高さのちょうど .5 は小さい方へ（Gill Sans 20 px の `middle` は 287.5/64。字も線も 4 px だけ動く。`m6-d1/review1-value/tie3.py`）。
/// % は、先に大きさを掛ける（`pct.py`）。
#[test]
fn ties_of_the_drop_go_up() {
    let e = Extents::new(18.0, 5.0, 2.0 * 287.5 / 64.0, 20.0);
    let p = placing(Baseline::Middle, None, None, 0.0, true).settle(&e);
    assert_eq!((p.at + p.nudge, p.line_y(60.0)), (4.0, 64.0));
    for (percent, px, want) in [(58.0, 25.0, -14.5), (70.0, 45.0, -31.5), (29.0, 50.0, -14.5), (53.0, 50.0, -26.5)] {
        assert_eq!(e.shift_of(Shift::Percent { percent, px, scale: 1.0 }), want);
    }
    // 倍率のある字は、ユーザー単位に戻して f32 で割合を取るので、11.5 に届かない（15 px × 1.5 倍の −50%。Chrome は 11 px。`refute1-value/c4d.py`）
    let shift = e.shift_of(Shift::Percent { percent: -50.0, px: screen_px(15.0, 1.5), scale: 1.5 });
    assert!(shift < 11.5 && shift > 11.499, "{shift}");
    // 1 em が 2 のべきでない書体の x の高さは、先に掛ける
    assert_eq!(x_height(Some(1062.0), 0.0, 0.0, 2000.0, 25.0), 1062.0 * 25.0 / 2000.0);
}

/// 丸める和は、部分ごとに 1/64 px の升に載せて足す：基準線の高さは四捨五入、`baseline-shift` は 1 つずつ 0 の側へ切り捨て（Chrome の境は
/// `m6-d1/unit64.py`・`unit64b.py`）。
#[test]
fn nudge_adds_the_parts_on_the_grid() {
    let moved = |text, align, x_height: f64, up: f64, shifts: &[f64]| {
        let shifts = shifts.iter().fold(Shifts::NONE, |sum, v| sum.with(*v));
        let p = Placing { text, own: None, align, usual: Baseline::Alphabetic, shifts, snapped: true }
            .settle(&Extents::new(up, 4.0, x_height, 20.0));
        p.at + p.nudge
    };
    let plain = |shifts: &[f64]| moved(Baseline::Alphabetic, None, 10.0, 16.0, shifts);
    // 正も負も 0 の側へ：31.9/64 は 31/64、−32.9/64 は −32/64（−0.5 は 0 へ）
    for (v, want) in [(31.9, 0.0), (32.0, 1.0), (-32.0, 0.0), (-32.9, 0.0), (-33.0, -1.0), (-96.9, -1.0), (-97.0, -2.0)]
    {
        assert!((plain(&[v / 64.0]) - want).abs() < 1e-12, "{v}/64");
    }
    // 1 つずつ：0.31（19.84/64）は 19/64 になる
    assert!((plain(&[0.31, 2.5125 - 0.31]) - 2.0).abs() < 1e-12);
    assert!((plain(&[0.31, 2.514_06 - 0.31]) - 3.0).abs() < 1e-12);
    // 基準線の高さは四捨五入：x の高さの半分が 287.36/64 なら 4、287.68/64 なら 5
    let middle = |half: f64| moved(Baseline::Middle, None, 2.0 * half, 16.0, &[]);
    assert!((middle(4.49) - 4.0).abs() < 1e-12 && (middle(4.495) - 5.0).abs() < 1e-12);
    // Georgia 27 px の middle（6.4995）は 7、Courier New 12.75 px の hanging と middle の和（8.8 ＋ 2.6957）は 12
    assert!((middle(6.4995) - 7.0).abs() < 1e-12);
    assert!((moved(Baseline::Middle, Some(Baseline::Hanging), 5.3914, 11.0, &[]) - 12.0).abs() < 1e-12);
}

/// 位置と丸める和（`m6-c1/check5/i5.py` で、Helvetica などの 37 px と 25 px・3 つの `text` の値・5 つの要素の値・4 つの `alignment-baseline`・
/// 2 つのずれの 240 組を、Chrome の画素と照らして外れ 0 だった式）を、場合分けのまま書き下したもの。
fn naive(e: &Extents, p: &Placing, shift: f64) -> (f64, i64, i64) {
    let h = |k: Baseline| match k {
        Baseline::Alphabetic => 0.0,
        Baseline::Middle => e.x_height() * 0.5,
        Baseline::Central => (e.up() - e.down()) * 0.5,
        Baseline::Hanging => 0.8 * e.up(),
        Baseline::Mathematical => 0.5 * e.up(),
        Baseline::Top => e.up(),
        Baseline::Bottom => 0.0 - e.down(),
    };
    let place = match (p.align, p.own) {
        (Some(a), None) => h(a) + h(p.text) - h(p.usual),
        (Some(a), Some(_)) => h(a),
        (None, None) => h(p.text),
        (None, Some(own)) => h(own),
    };
    // 描く位置は 1/64 px の升の数（整数）で
    let near = |k: Baseline| (h(k) * 64.0 - 0.5).ceil() as i64;
    let cut = (shift * 64.0) as i64;
    let (on, grid) = match (p.align, p.own) {
        (Some(a), None) => (near(a) + near(p.text) - near(p.usual), near(a) + near(p.text) - near(p.usual)),
        (Some(a), Some(own)) => (near(a), near(a) + near(p.text) - near(own)),
        (None, None) => (near(p.text), near(p.text)),
        (None, Some(own)) => (near(own), near(p.text)),
    };
    let snap = if p.snapped { (grid + cut + 32).div_euclid(64) * 64 - grid - cut } else { 0 };
    (place + shift, on + cut, snap)
}

#[test]
fn placing_matches_the_case_by_case_form() {
    let mut rng = ChaCha::from_u64(0x6d31);
    let mut halves = 0;
    for i in 0..20_000 {
        let one_piece = |rng: &mut ChaCha, n: u64| rng.below(n) as f64;
        let (up, down) = (one_piece(&mut rng, 60), one_piece(&mut rng, 30));
        // 半分ずつは、端数が 1/4 px で割り切れる値（四捨五入の境に当たる）
        let quarter = |rng: &mut ChaCha, n: u64| rng.below(4 * n) as f64 / 4.0;
        let x_height = if i % 2 == 0 { quarter(&mut rng, 40) } else { one_piece(&mut rng, 1 << 20) / 30_000.0 };
        let shifts =
            if i % 2 == 0 { quarter(&mut rng, 20) - 10.0 } else { one_piece(&mut rng, 1 << 20) / 50_000.0 - 10.0 };
        let kind = |rng: &mut ChaCha| KINDS[rng.below(7) as usize];
        let text = kind(&mut rng);
        let own = (rng.below(3) > 0).then(|| kind(&mut rng));
        let align = (rng.below(2) > 0).then(|| kind(&mut rng));
        let e = Extents::new(up, down, x_height, 20.0);
        let snapped = rng.below(4) > 0;
        // 縦書きは、既定が `central` で、丸めない
        let usual = if snapped || rng.below(2) == 0 { Baseline::Alphabetic } else { Baseline::Central };
        let p = Placing { usual, ..placing(text, own, align, shifts, snapped) };
        let (got, want) = (p.settle(&e), naive(&e, &p, shifts));
        assert!((got.at - want.0).abs() < 1e-9, "{p:?} {e:?} {got:?} {want:?}");
        assert_eq!((got.shift * 64.0, got.snap * 64.0), (want.1 as f64, want.2 as f64), "{p:?} {e:?}");
        assert_eq!(got.nudge, if p.snapped { got.shift + got.snap - got.at } else { 0.0 });
        let y = rng.below(1 << 20) as f64 / 8000.0 - 60.0;
        assert_eq!(got.line_y(y), naive_line(&e, want.1, want.2, y), "{p:?} {e:?} {y}");
        let left = ((y - e.down()) * 64.0 - want.1 as f64) as i64;
        assert_eq!(got.line_x(y), left as f64 / 64.0 + e.down(), "{p:?} {e:?} {y}");
        assert!(got.nudge.abs() < 0.5 + 4.0 / 64.0);
        halves += u32::from(got.nudge == 0.5);
    }
    assert!(halves > 500, "四捨五入の境に当たった例が {halves}");
}

/// 積もりは境（±2⁹⁶）で止まり、NaN は 0。
#[test]
fn everything_stays_finite() {
    let wild = [0.0, -0.0, 1.0, -1.0, 0.5, 1e-320, 1e300, -1e300, f64::MAX, f64::INFINITY, f64::NEG_INFINITY, f64::NAN];
    for a in wild {
        for b in wild {
            let e = Extents::new(a, b, a, b);
            for k in KINDS {
                assert!(e.drop(k).is_finite());
                for shifts in wild {
                    let p = placing(k, Some(Baseline::Top), Some(Baseline::Central), shifts, true).settle(&e);
                    assert!(
                        p.at.abs() <= FAR
                            && p.nudge.is_finite()
                            && p.line_y(a).abs() <= FAR
                            && p.line_x(a).abs() <= FAR,
                        "{a} {b} {k:?} {shifts} {p:?}"
                    );
                }
            }
            for s in [
                Shift::Sub,
                Shift::Super,
                Shift::Length { len: a, scale: b },
                Shift::Percent { percent: a, px: b, scale: a },
            ] {
                assert!(e.shift_of(s).abs() <= FAR);
            }
            let sum = Shifts::NONE.with(a).with(b);
            assert!(sum.sum.abs() <= FAR && sum.cut.abs() <= FAR && x_height(Some(a), b, a, 1.0, b).is_finite());
            assert!(x_height(None, a, b, 1.0, a).is_finite());
        }
    }
    assert_eq!(Shifts::NONE.with(FAR).with(FAR), Shifts { sum: FAR, cut: FAR });
    // 1 つずつ切り捨てる（和の .01 を切り捨てると 0）
    assert_eq!(Shifts::NONE.with(0.02).with(-0.01).cut, 1.0 / 64.0);
    assert_eq!(x_height(Some(5.0), 0.0, 0.0, 0.0, 20.0), FAR);
    assert_eq!(bounded(f64::NAN), 0.0);
}
