//! 寸法と可変の軸の試験。
#![allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::unwrap_used)]

use sumie_testkit::font_gen::{FontBuilder, Os2, fvar, os2, post};

use super::*;
use crate::budget::Budget;
use crate::cancel::Never;
use crate::error::Stage;
use crate::font::sfnt::Container;

fn read(f: &FontBuilder, style: Style) -> Metrics {
    let file = f.build();
    let b = Budget::new(Stage::FontSet, u64::MAX, u64::MAX, &Never);
    let tables = Container::read(&file).unwrap().tables(&b, 0).unwrap().unwrap();
    Metrics::read(&file, &tables, style, &mut Quota::new(&b)).unwrap()
}

fn plain() -> FontBuilder {
    FontBuilder::new(1000, &[(500, 0)])
}

fn with(v: Os2) -> FontBuilder {
    plain().table(b"OS/2", os2(&v))
}

const NONE: Style = Style { bold: false, sloped: false, plain: false };

/// 高さは `hhea`。上が 0 以下なら typo、それも 0 以下なら win。下は符号を外す。
#[test]
fn heights() {
    let v = Os2 { typo: (750, -250), win: (900, 300), ..Os2::default() };
    let hhea = |up: i16, down: i16, v: Os2| {
        let m = read(&with(v).patch(b"hhea", 4, &up.to_be_bytes()).patch(b"hhea", 6, &down.to_be_bytes()), NONE);
        (m.ascent, m.descent)
    };
    assert_eq!(hhea(1050, -450, v), (1050, 450));
    assert_eq!(hhea(800, 500, v), (800, 500));
    assert_eq!(hhea(800, 0, v), (800, 0));
    assert_eq!(hhea(800, i16::MIN, v), (800, 32_768));
    assert_eq!(hhea(0, -450, v), (750, 250));
    assert_eq!(hhea(-5, -450, v), (750, 250));
    assert_eq!(hhea(0, 0, Os2 { typo: (0, -9), ..v }), (900, 300));
    assert_eq!(hhea(0, -1, Os2 { typo: (0, 0), win: (0, 7), ..v }), (0, 0));
    // USE_TYPO_METRICS（7 ビット目）は見ない
    assert_eq!(hhea(1050, -450, Os2 { selection: 0x80, ..v }), (1050, 450));
    let m = read(&plain().patch(b"hhea", 4, &[0, 0]), NONE);
    assert_eq!((m.ascent, m.descent), (0, 0));
}

/// x の高さと大文字の高さは、版 2 からの欄。0 と負は書いていないとみなす。
#[test]
fn small_heights() {
    let get = |version, x_height, cap_height| {
        let m = read(&with(Os2 { version, x_height, cap_height, ..Os2::default() }), NONE);
        (m.x_height, m.cap_height)
    };
    assert_eq!((get(2, 480, 700), get(4, -3, 700), get(4, 480, 0)), ((480, 700), (0, 700), (480, 0)));
    assert_eq!(get(1, 480, 700), (0, 0));
    // 版が 2 と言っても、欄が切れていればない
    let cut = with(Os2 { x_height: 480, cap_height: 700, ..Os2::default() });
    let mut short = os2(&Os2 { x_height: 480, cap_height: 700, ..Os2::default() });
    short.truncate(88);
    assert_eq!(read(&cut.table(b"OS/2", short), NONE).x_height, 480);
}

/// 太さ：`OS/2` の値のまま。太字の印：旗か様式の名前（太さは見ない）。
#[test]
fn weights() {
    let get = |weight, selection, mac: u16, bold| {
        let f = with(Os2 { weight, selection, ..Os2::default() }).patch(b"head", 44, &mac.to_be_bytes());
        let m = read(&f, Style { bold, ..NONE });
        (m.weight, m.bold)
    };
    let weights = [10, 275, 600, 1000];
    assert_eq!(weights.map(|w| get(w, 0, 0, false)), weights.map(|w| (w, false)));
    // 範囲の外は 400
    assert_eq!([0, 5, 9, 1001, u16::MAX].map(|w| get(w, 0, 0, false)), [(400, false); 5]);
    // 旗と名前は印だけを変え、太さは変えない
    assert_eq!([get(400, 0x20, 0, false), get(400, 0, 1, false), get(400, 0, 0, true)], [(400, true); 3]);
    assert_eq!([get(300, 0x20, 1, true), get(0, 0, 1, false)], [(300, true), (400, true)]);
    assert_eq!(get(400, !0x20, !1, false), (400, false));
    // OS/2 がない（か、太さの欄の前で切れている）書体だけは、`head` の太字の旗を太さにする。様式の名前では変えない
    let bare = |mac: u8, bold| {
        let f = plain().patch(b"head", 45, &[mac]);
        [f.clone(), f.table(b"OS/2", vec![0; 5])].map(|f| read(&f, Style { bold, ..NONE })).map(|m| (m.weight, m.bold))
    };
    assert_eq!(
        [bare(0, false), bare(1, false), bare(0, true)],
        [[(400, false); 2], [(700, true); 2], [(400, true); 2]]
    );
}

#[test]
fn widths() {
    let get = |width| read(&with(Os2 { width, ..Os2::default() }), NONE).stretch;
    assert_eq!((1..=9).map(get).collect::<Vec<_>>(), [500, 625, 750, 875, 1000, 1125, 1250, 1500, 2000]);
    assert_eq!((get(0), get(10), get(u16::MAX), read(&plain(), NONE).stretch), (1000, 1000, 1000, 1000));
}

/// 傾き：旗か様式の名前。`post` の角度は値として持つだけで、傾いた書体とはみなさない。
#[test]
fn slopes() {
    let get =
        |selection, mac: u8| read(&with(Os2 { selection, ..Os2::default() }).patch(b"head", 45, &[mac]), NONE).sloped;
    assert_eq!([get(1, 0), get(1 << 9, 0), get(0, 2)], [true; 3]);
    assert_eq!([get(0, 0), get(0x7e, 1), get(0, 0xfd)], [false; 3]);
    assert!(read(&plain(), Style { sloped: true, ..NONE }).sloped);
    assert_eq!([read(&plain(), Style { plain: true, ..NONE }).plain, read(&plain(), NONE).plain], [true, false]);
    let m = read(&plain().table(b"post", post(-12 << 16)), NONE);
    assert_eq!((m.angle, m.sloped), (-12 << 16, false));
    assert_eq!(read(&plain(), NONE).angle, 0);
}

const ONE: i32 = 1 << 16;

/// 可変の軸の範囲と、名前つきの実体。
#[test]
fn variable_axes() {
    let axes = [
        (*b"opsz", [8 * ONE, 12 * ONE, 144 * ONE]),
        (*b"wght", [100 * ONE, 400 * ONE, 900 * ONE]),
        (*b"wght", [0, 0, 0]),
        (*b"slnt", [-10 * ONE, ONE, 0]),
        (*b"ital", [3, 1, 9]),
    ];
    let instances = [(256, vec![12 * ONE, 100 * ONE, 0, 0, 0]), (257, vec![12 * ONE, 900 * ONE, 0, 5, 0])];
    let d = fvar(&axes, &instances);
    let m = read(&plain().table(b"fvar", d.clone()), NONE);
    let range = |min, default, max| AxisRange { min, default, max };
    assert_eq!(m.axis_count, 5);
    // 同じ軸は前のもの。並びの崩れた範囲は既定の値に固定する
    assert_eq!(m.axis(RegisteredAxis::Weight), Some(range(100 * ONE, 400 * ONE, 900 * ONE)));
    assert_eq!(m.axis(RegisteredAxis::Slant), Some(range(ONE, ONE, ONE)));
    assert_eq!((m.axis(RegisteredAxis::Width), m.axis(RegisteredAxis::Italic)), (None, Some(range(1, 1, 1))));

    let f = Fvar::read(&d).unwrap();
    assert_eq!((f.axes(), f.instances()), (5, 2));
    assert_eq!(f.axis(0), Some(Axis { tag: Tag(*b"opsz"), range: range(8 * ONE, 12 * ONE, 144 * ONE) }));
    assert_eq!(f.axis(5), None);
    let i = f.instance(1).unwrap();
    assert_eq!((i.name, i.coord(1), i.coord(3), i.coord(5)), (257, Some(900 * ONE), Some(5), None));
    assert!(f.instance(2).is_none());
    // PostScript の名前の番号が付いた実体（1 つが 2 バイト長い）
    let mut long = fvar(&axes[..1], &[]);
    long.splice(12..16, [0, 1, 0, 10]);
    long.extend([1, 2, 0, 0, 0, 9, 0, 0, 1, 1]);
    let f = Fvar::read(&long).unwrap();
    assert_eq!(f.instance(0).map(|i| (i.name, i.coord(0))), Some((0x102, Some(9 * ONE))));
}

/// 読めない `fvar`：可変の書体とみなさない。
#[test]
fn broken_variable_axes() {
    let axis = (*b"wght", [0, 0, ONE]);
    let good = fvar(&[axis], &[(9, vec![0])]);
    let edit = |at: usize, v: u16| {
        let mut d = good.clone();
        d.splice(at..at + 2, v.to_be_bytes());
        Fvar::read(&d).map(|f| (f.axes(), f.instances()))
    };
    assert_eq!(edit(0, 1), Some((1, 1)));
    // 版・軸の数（0 と、手元より多い数）・軸の大きさ
    assert_eq!([edit(0, 2), edit(8, 0), edit(8, 3), edit(10, 19)], [None; 4]);
    // 実体の大きさが足りなければ、実体だけない
    assert_eq!((edit(14, 7), edit(14, 0)), (Some((1, 0)), Some((1, 0))));
    let many = |n: usize| Fvar::read(&fvar(&vec![axis; n], &[])).map(|f| f.axes());
    assert_eq!((many(MAX_AXES), many(MAX_AXES + 1)), (Some(MAX_AXES), None));
    assert!(Fvar::read(&good[..30]).is_none() && Fvar::read(&[]).is_none());
    let m = read(&plain().table(b"fvar", good[..30].to_vec()), NONE);
    assert_eq!((m.axis_count, m.axis(RegisteredAxis::Weight)), (0, None));
}

/// 軸を見る分は、軸ごとに 1 歩を払う。
#[test]
fn axes_pay() {
    let work = |n: usize| {
        let axes = vec![(*b"wght", [0, 0, ONE]); n];
        let file = plain().table(b"fvar", if n == 0 { vec![0; 4] } else { fvar(&axes, &[]) }).build();
        let b = Budget::new(Stage::FontSet, u64::MAX, u64::MAX, &Never);
        let tables = Container::read(&file).unwrap().tables(&b, 0).unwrap().unwrap();
        let before = b.work();
        Metrics::read(&file, &tables, NONE, &mut Quota::new(&b)).unwrap();
        b.work() - before
    };
    assert_eq!([work(0), work(1), work(MAX_AXES)], [0, 1, 64].map(|n| n * crate::cost::INDEX_STEP));
}

/// 飾りの線の太さは `post` の 10 バイト目から。欄の前で切れた表は、ない。
#[test]
fn underline_thickness_of_post() {
    let mut post = vec![0u8; 32];
    post[8..12].copy_from_slice(&[0xff, 0x9c, 0x00, 0x32]);
    assert_eq!(underline_thickness(&post), Some(50));
    post[10] = 0xff;
    assert_eq!(underline_thickness(&post), Some(-206));
    assert_eq!((underline_thickness(&post[..12]), underline_thickness(&post[..11])), (Some(-206), None));
    assert_eq!(underline_thickness(&[]), None);
}
