//! 輪郭の試験の書体（M5 の単位 G）。ファズの対象 `font_glyf`・`font_cff` の種（`fuzz/seeds/` にコミットしたものと同じ）と、
//! `tests/mutate_outline.rs` の元。どれも自作で、字形の並びの意味は [`glyf_seeds`]・[`cff_seeds`] の中に書く。

use super::glyph::{
    Cff, CffPart, Matrix, Part, Pt, SCALED_OFFSET, UNSCALED_OFFSET, USE_MY_METRICS, charstring, composite, simple,
};
use super::{Be, FontBuilder, collection};

const TRIANGLE: &[Pt] = &[(100, 0, true), (300, 0, true), (200, 250, true)];
const SQUARE: &[Pt] = &[(0, 0, true), (100, 0, true), (100, 100, true), (0, 100, true)];

/// 左の余白が xMin と同じ（ずれない）書体。
fn straight(glyphs: &[Vec<u8>]) -> FontBuilder {
    let metrics: Vec<(u16, i16)> = glyphs.iter().map(|g| (500, x_min(g))).collect();
    FontBuilder::new(1000, &metrics)
}

fn x_min(glyph: &[u8]) -> i16 {
    glyph.get(2..4).map_or(0, |b| i16::from_be_bytes([b[0], b[1]]))
}

/// 単純な字形と複合の字形の、いろいろな形（1 番が三角、2 番が四角。0 番と 3 番は空）。
pub fn glyf_shapes() -> Vec<(&'static str, Vec<u8>)> {
    let none = [0; 4];
    let one = |p: Part| composite(none, &[p]);
    let mut out = vec![
        ("空", vec![]),
        ("三角", simple(&[TRIANGLE])),
        ("四角", simple(&[SQUARE])),
        ("空 2", vec![]),
        ("外から始まり上で終わる", simple(&[&[(0, 0, false), (100, 0, true), (100, 100, true)]])),
        ("外から始まり外で終わる", simple(&[&[(0, 0, false), (100, 0, true), (100, 101, false)]])),
        ("全部が外", simple(&[&[(0, 0, false), (101, 0, false), (101, 101, false)]])),
        ("点が 1 つの輪郭と三角", simple(&[&[(50, 50, true)], TRIANGLE])),
        ("外の点が 1 つの輪郭", simple(&[&[(50, 50, false)]])),
        ("点が 2 つの輪郭", simple(&[&[(50, 50, true), (60, 70, true)]])),
        ("上と外の 2 点", simple(&[&[(50, 50, true), (60, 70, false)]])),
        ("終わりが始めと同じ点", simple(&[&[(0, 0, true), (100, 0, true), (100, 100, true), (0, 0, true)]])),
        ("間に空の輪郭", simple(&[TRIANGLE, &[], SQUARE])),
        (
            "くり返しの旗と長い差",
            simple(&[&[(0, 0, true), (1, 1, true), (2, 2, true), (3, 3, true), (900, -900, true)]]),
        ),
        ("輪郭の数が 0", simple(&[])),
        ("ずらした部品", composite(none, &[Part::at(1, 10, -20), Part::at(2, 300, 400)])),
        ("倍", one(Part::at(1, 50, 60).matrix(&[8192]))),
        ("横と縦の倍", one(Part::at(1, 50, 60).matrix(&[8192, -16384]))),
        ("行列", one(Part::at(1, 50, 60).matrix(&[8192, 4096, -2048, 16384]))),
        ("ずらしにも行列", one(Part::at(1, 50, 60).matrix(&[8192, 4096, -2048, 16384]).flags(SCALED_OFFSET))),
        ("両方の印", one(Part::at(1, 50, 60).matrix(&[8192]).flags(SCALED_OFFSET | UNSCALED_OFFSET))),
        ("点を合わせる", composite(none, &[Part::at(2, 50, 60), Part::anchored(1, 2, 1).matrix(&[8192])])),
        ("300 番の点に合わせる", composite(none, &[Part::at(2, 0, 0), Part::anchored(1, 300, 1)])),
        ("合わせる点がない", composite(none, &[Part::anchored(1, 0, 0)])),
        ("入れ子", composite(none, &[Part::at(16, 10, 0).matrix(&[8192]), Part::at(15, 0, 0), Part::at(3, 1, 1)])),
        ("自分が部品", composite(none, &[Part::at(1, 10, 0), Part::at(25, 0, 0)])),
        ("ない字形が部品", composite(none, &[Part::at(1, 10, 0), Part::at(999, 0, 0)])),
        ("部品の余白を使う印", composite([7, 0, 0, 0], &[Part::at(1, 10, 0).flags(USE_MY_METRICS)])),
    ];
    let mut cut = simple(&[TRIANGLE]);
    cut.pop();
    out.push(("座標が 1 バイト足りない", cut));
    let mut back = simple(&[TRIANGLE, TRIANGLE]);
    back[10..14].copy_from_slice(&[0, 5, 0, 3]);
    out.push(("輪郭の終わりが戻る", back));
    let mut more = composite(none, &[Part::at(1, 10, 0)]);
    more[11] |= 0x20;
    out.push(("続きの部品がない", more));
    let mut minus = composite(none, &[Part::at(1, 10, 0)]);
    minus[1] = 0xfe;
    out.push(("輪郭の数が −2", minus));
    let inner = u16::try_from(out.len()).expect("小さい");
    out.push(("四角の点に合わせた三角", composite(none, &[Part::at(2, 0, 0), Part::anchored(1, 2, 0)])));
    out.push((
        "外の部品のあとに、中で点を合わせる字形",
        composite(none, &[Part::at(1, 1000, 0), Part::at(inner, 10, 20)]),
    ));
    out
}

/// 点を旗のくり返しだけで作る字形：`points` 点を、どれも (0, 0) に置く（2 バイトで 256 点）。
fn repeated(points: usize) -> Vec<u8> {
    let mut b = Be::new().i16(1).zeros(8).u16(u16::try_from(points - 1).expect("65,536 点まで")).u16(0);
    let mut left = points;
    while left > 0 {
        let run = left.min(256);
        b = b.bytes(&[0x01 | 0x08 | 0x10 | 0x20, u8::try_from(run - 1).expect("256 まで")]);
        left -= run;
    }
    b.0
}

/// ファズの対象 `font_glyf` の種。
pub fn glyf_seeds() -> Vec<(&'static str, Vec<u8>)> {
    let shapes: Vec<Vec<u8>> = glyf_shapes().into_iter().map(|s| s.1).collect();
    let none = [0; 4];
    // 左の余白が xMin と違う字形と、それを部品にする字形
    let moved = [
        vec![],
        simple(&[TRIANGLE]),
        composite([100, 0, 300, 250], &[Part::at(1, 10, 0), Part::at(1, 0, 300).flags(USE_MY_METRICS)]),
        composite([5, 0, 0, 0], &[Part::at(2, 0, 0).matrix(&[8192]), Part::anchored(1, 0, 2)]),
    ];
    let bearings = [(500, 0), (500, 30), (600, -40), (600, 50)];
    // k 番が k + 1 番を 2 つ使う：置く字形の数は 2 の冪で増える
    let doubling = |depth: u16| -> Vec<Vec<u8>> {
        (0..=depth)
            .map(|k| {
                if k == depth {
                    simple(&[SQUARE])
                } else {
                    composite(none, &[Part::at(k + 1, 1, 0), Part::at(k + 1, 0, 1)])
                }
            })
            .collect()
    };
    // k 番が k + 1 番を 1 つ使う：深さだけが増える
    let chain = |depth: u16| -> Vec<Vec<u8>> {
        (0..=depth)
            .map(|k| {
                if k == depth {
                    simple(&[TRIANGLE])
                } else {
                    composite(none, &[Part::at(k + 1, 1, 2).matrix(&[-12000, 9000, 8000, 16000])])
                }
            })
            .collect()
    };
    let many = [vec![], simple(&[&SQUARE[..2]]), composite(none, &vec![Part::at(1, 3, 0); 1024])];
    let too_many = [vec![], simple(&[&SQUARE[..2]]), composite(none, &vec![Part::at(1, 3, 0); 1025])];
    // ちょうど 65,536 点と、1 点の輪郭を足した 65,537 点
    let full = [
        repeated(65_536),
        repeated(1),
        composite(none, &[Part::at(0, 1, 0)]),
        composite(none, &[Part::at(1, 0, 0), Part::at(0, 1, 0)]),
    ];
    // 点のない輪郭ばかりの字形：合わせてちょうど 65,536 本と、65,537 本
    let empties = |n: usize| -> Vec<&[Pt]> { std::iter::once(SQUARE).chain(vec![&[][..]; n - 1]).collect() };
    let hollow = [
        simple(&empties(32_767)),
        simple(&[SQUARE, SQUARE]),
        composite(none, &[Part::at(0, 1, 0), Part::at(0, 2, 0), Part::at(1, 3, 0)]),
        composite(none, &[Part::at(0, 1, 0), Part::at(0, 2, 0), Part::at(1, 3, 0), Part::at(4, 0, 0)]),
        simple(&[SQUARE]),
    ];
    let mut lies = straight(&shapes[..4]).with_glyf(&shapes[..4], true);
    if let Some((_, loca)) = lies.tables.iter_mut().find(|t| &t.0 == b"loca") {
        // 逆順・表の外・切れた終わり
        loca[4..8].copy_from_slice(&u32::MAX.to_be_bytes());
        loca.truncate(loca.len() - 4);
    }
    vec![
        ("shapes", straight(&shapes).with_glyf(&shapes, true).build()),
        ("short-loca", straight(&shapes).with_glyf(&shapes, false).build()),
        ("bearings", FontBuilder::new(2048, &bearings).with_glyf(&moved, true).build()),
        ("few-metrics", FontBuilder::with_long_metrics(2048, &bearings, 1).with_glyf(&moved, true).build()),
        ("no-hmtx", FontBuilder::new(2048, &bearings).with_glyf(&moved, true).without(b"hmtx").build()),
        ("doubling", straight(&doubling(11)).with_glyf(&doubling(11), true).build()),
        ("chain", straight(&chain(17)).with_glyf(&chain(17), true).build()),
        ("many-parts", straight(&many).with_glyf(&many, true).build()),
        ("too-many-parts", straight(&too_many).with_glyf(&too_many, true).build()),
        ("full", straight(&full).with_glyf(&full, true).build()),
        ("hollow", straight(&hollow).with_glyf(&hollow, true).build()),
        ("lies", lies.build()),
        (
            "collection",
            collection(&[
                straight(&shapes).with_glyf(&shapes, true),
                FontBuilder::new(16, &bearings).with_glyf(&moved, false),
            ]),
        ),
    ]
}

/// Type 2 の命令の、いろいろな並び（1 つが 1 字形）。
pub const PROGRAMS: &[&str] = &[
    "endchar",
    "100 200 rmoveto 300 hlineto 400 vlineto endchar",
    // 終わりの書いていない並び・いちばん外の return・終わりの後ろの命令
    "100 200 rmoveto 300 hlineto 400 vlineto",
    "100 200 rmoveto 300 hlineto return 400 vlineto endchar",
    "100 200 rmoveto 300 hlineto endchar 400 vlineto",
    // 副手続き：0 は return あり、1 は endchar なしで終わる、2 は endchar、3 は自分を呼ぶ
    "-107 callsubr 5 hlineto endchar",
    "-106 callsubr 5 hlineto endchar",
    "-105 callsubr 5 hlineto endchar",
    "-104 callsubr endchar",
    "-107 callgsubr 5 hlineto endchar",
    "500 callsubr endchar",
    "callsubr",
    // 幅
    "77 100 200 rmoveto 300 hlineto endchar",
    "77 200 vmoveto 300 hlineto endchar",
    "77 100 hmoveto 300 hlineto endchar",
    "77 endchar",
    "77 10 20 hstem 100 200 rmoveto 300 hlineto endchar",
    "1 77 100 200 rmoveto 300 hlineto endchar",
    "100 200 rmoveto 300 hlineto 77 1 2 rmoveto 5 hlineto endchar",
    "100 rmoveto 300 hlineto endchar",
    // 移動のない線・描かない移動・続く移動
    "300 hlineto 400 vlineto endchar",
    "100 200 rmoveto 50 60 rmoveto endchar",
    "100 200 rmoveto 1 2 rlineto 50 hmoveto 3 4 rlineto endchar",
    // 線と曲線の引数の数
    "0 0 rmoveto 1 2 3 4 5 6 rlineto endchar",
    "0 0 rmoveto 1 2 3 rlineto endchar",
    "0 0 rmoveto 1 2 3 4 5 hlineto 1 2 3 vlineto endchar",
    "0 0 rmoveto hlineto endchar",
    "0 0 rmoveto 1 2 3 4 5 6 7 8 9 10 11 12 rrcurveto endchar",
    "0 0 rmoveto 1 2 3 4 5 6 7 rrcurveto endchar",
    "0 0 rmoveto 1 2 3 4 5 6 7 8 9 10 11 12 13 14 rcurveline endchar",
    "0 0 rmoveto 1 2 3 4 5 6 rcurveline endchar",
    "0 0 rmoveto 1 2 3 4 5 6 7 8 9 10 rlinecurve endchar",
    "0 0 rmoveto 1 2 3 4 5 6 rlinecurve endchar",
    "0 0 rmoveto 1 2 3 4 5 6 7 8 9 vvcurveto 1 2 3 4 vvcurveto endchar",
    "0 0 rmoveto 1 2 3 4 5 6 7 8 9 hhcurveto 1 2 3 4 hhcurveto endchar",
    "0 0 rmoveto 1 2 3 4 5 6 hhcurveto endchar",
    "0 0 rmoveto 1 2 3 4 hvcurveto 1 2 3 4 5 hvcurveto 1 2 3 4 5 6 7 8 9 hvcurveto endchar",
    "0 0 rmoveto 1 2 3 4 vhcurveto 1 2 3 4 5 vhcurveto 1 2 3 4 5 6 7 8 9 10 11 12 vhcurveto endchar",
    "0 0 rmoveto 1 2 3 hvcurveto endchar",
    // flex
    "0 0 rmoveto 10 20 30 40 50 60 70 hflex endchar",
    "0 0 rmoveto 10 20 30 40 50 60 70 80 90 100 110 120 50 flex endchar",
    "0 0 rmoveto 10 20 30 40 50 60 70 80 90 hflex1 endchar",
    "0 0 rmoveto 10 20 30 40 50 60 70 80 90 95 11 flex1 endchar",
    "0 0 rmoveto 20 10 40 30 60 50 80 70 95 90 11 flex1 endchar",
    "0 0 rmoveto 10 20 30 40 50 60 hflex endchar",
    // hint：2 本 ＋ 書いていない 7 本で、後ろの印は 2 バイト
    "10 20 30 40 hstemhm 1 2 3 4 5 6 7 8 9 10 11 12 13 14 hintmask #80ff 1 2 rmoveto 3 hlineto cntrmask #0102 endchar",
    "5 hintmask 1 2 rmoveto 3 hlineto endchar",
    "10 20 vstem 30 40 vstemhm hintmask",
    "1 2 rmoveto 3 hlineto dotsection 4 vlineto endchar",
    // 計算
    "0 0 rmoveto 1 3 div 300 mul hlineto -1 3 div 300.5 mul vlineto 7 -2 div hlineto endchar",
    "0 0 rmoveto 2 sqrt 100 mul hlineto -5 abs vlineto 5 neg hlineto random vlineto endchar",
    "0 0 rmoveto 1 0 div hlineto endchar",
    "0 0 rmoveto -1 sqrt hlineto endchar",
    "0 0 rmoveto 1 2 3 4 5 6 5 2 roll rlineto 1 2 3 4 3 -1 roll rlineto 1 2 0 5 roll rlineto endchar",
    "0 0 rmoveto 1 2 3 9 1 roll rlineto endchar",
    "0 0 rmoveto 10 20 30 1 index -1 index 4 index rlineto endchar",
    "0 0 rmoveto 10 9 index rlineto endchar",
    "0 0 rmoveto 77 5 put 5 get 6 get rlineto endchar",
    "0 0 rmoveto 77 32 put 1 hlineto endchar",
    "0 0 rmoveto 1 2 3 4 ifelse 1 2 4 3 ifelse rlineto 1 0 and 1 0 or rlineto 0 not 5 5 eq rlineto endchar",
    "0 0 rmoveto 1 2 exch 3 drop rlineto 4 dup rlineto 5 6 add 7 8 sub rlineto endchar",
    // 大きな数（16.16 の端で止まる計算と、止まらない位置）
    "0 0 rmoveto 32767 32767 mul hlineto -32768 32767 add vlineto -32768 neg hlineto 32767 32767 add hlineto endchar",
    "32767 32767 rmoveto 32767 32767 32767 32767 32767 32767 rlineto 30.5 hlineto endchar",
    // 積み上げの端：48 個と 49 個
    "0 0 rmoveto 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31 32 33 34 35 36 \
     37 38 39 40 41 42 43 44 45 46 47 48 rlineto endchar",
    "0 0 rmoveto 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31 32 33 34 35 36 \
     37 38 39 40 41 42 43 44 45 46 47 48 49 rlineto endchar",
    // 決まっていない命令
    "1 2 rmoveto 3 hlineto #02 endchar",
    "1 2 rmoveto 3 hlineto #0c63 endchar",
    "1 2 rmoveto 3 hlineto #0c",
    "1 2 rmoveto 3 hlineto #1c00",
];

/// 古い合成の試験の字形（1 番が `!`、2 番が `"`。StandardEncoding の 33 と 34）。
pub const ACCENTS: &[&str] = &[
    "endchar",
    "10 20 rmoveto 30 hlineto 40 vlineto endchar",
    "77 500 500 rmoveto 60 hlineto 70 vlineto endchar",
    "7 9 33 34 endchar",
    "600 7.5 9 33 34 endchar",
    "100 200 rmoveto 5 hlineto 6 vlineto 7 9 33 34 endchar",
    "7 9 33 200 endchar",
    "7 9 33 36 endchar",
    "7 9 256 34 endchar",
    "1 2 3 endchar",
];

/// ファズの対象 `font_cff` の種。
pub fn cff_seeds() -> Vec<(&'static str, Vec<u8>)> {
    let font = |upem: u16, cff: &Cff| FontBuilder::new(upem, &vec![(500, 0); cff.chars.len()]).with_cff(cff).build();
    let programs = Cff::new(PROGRAMS).globals(&["1 2 rmoveto 3 hlineto return"]).subrs(
        0,
        &[
            "100 200 rmoveto 300 hlineto 400 vlineto return",
            "100 200 rmoveto 300 hlineto 400 vlineto",
            "100 200 rmoveto 300 hlineto 400 vlineto endchar",
            "-104 callsubr",
        ],
    );
    // 字形 k の文字列の番号は k + 1（! が 2、" が 3 なので、1 番と 2 番）
    let count = u16::try_from(ACCENTS.len()).expect("小さい");
    let accents = |charset: Option<Vec<u8>>| Cff { charset, ..Cff::new(ACCENTS) };
    let form0 = (1..count).fold(Be::new().u8(0), |b, k| b.u16(k + 1)).0;
    let form1 = Be::new().u8(1).u16(2).u8(0).u16(3).u8(200).0;
    let form2 = Be::new().u8(2).u16(2).u16(300).0;
    // k 番が k + 1 番を 10 回呼ぶ：呼び出しの数は 10 の冪で増える
    let calls: Vec<String> = (0..9)
        .map(|k| format!("{} callsubr ", k + 1 - 107).repeat(10) + "return")
        .chain(["1 hlineto".into()])
        .collect();
    let calls: Vec<&str> = calls.iter().map(String::as_str).collect();
    // 呼び出しの深さが 10 と 11
    let deep: Vec<String> = (0..10).map(|k| format!("{} callsubr return", k + 1 - 107)).collect();
    let deep: Vec<&str> = deep.iter().map(String::as_str).chain(["1 2 rlineto return"]).collect();
    // 命令と数がちょうど 65,536 個と、65,537 個（呼び出し 1 回で 257 個）
    let lines = "1 hlineto ".repeat(127);
    let long = format!("0 0 rmoveto {}{lines}endchar", "-107 callsubr ".repeat(254));
    let longer = long.replace("endchar", "dotsection endchar");
    let long = Cff::new(&[&long, &longer]).subrs(0, &[&(lines + "return")]);
    // CID の書体：FD が 2 つ（行列と副手続きが違う）、字形 0〜1 が FD 0、2〜3 が FD 1
    let square = "10 20 rmoveto -107 callsubr endchar";
    let cid = |top: Option<Matrix>, one: Option<Matrix>, two: Option<Matrix>, select: Vec<u8>| Cff {
        matrix: top,
        parts: vec![
            CffPart { matrix: one, subrs: vec![charstring("30 hlineto 40 vlineto return")] },
            CffPart { matrix: two, subrs: vec![charstring("50 60 rlineto 70 hlineto return")] },
        ],
        select: Some(select),
        charset: Some(vec![2, 0, 1, 0, 2]),
        ..Cff::new(&[square, square, square, square])
    };
    let ranges = || Be::new().u8(3).u16(2).u16(0).u8(0).u16(2).u8(1).u16(4).0;
    let em: Matrix = ["0.001", "0", "0", "0.001", "0", "0"];
    let half: Matrix = ["0.5", "0", "0", "0.5", "0", "0"];
    let skew: Matrix = ["0.001", "0", "2.5E-4", "0.0012", "0.05", "-0.02"];
    let with = |m: Matrix| Cff { matrix: Some(m), ..Cff::new(&["endchar", PROGRAMS[1]]) };
    vec![
        ("programs", font(1000, &programs)),
        ("programs-2048", font(2048, &programs)),
        ("accents", font(1000, &accents(Some(form0)))),
        ("accents-ranges", font(1000, &accents(Some(form1)))),
        ("accents-wide-ranges", font(1000, &accents(Some(form2)))),
        ("accents-iso", font(1000, &accents(None))),
        ("accents-expert", font(1000, &Cff { charset_id: Some(1), ..Cff::new(ACCENTS) })),
        ("calls", font(1000, &Cff::new(&["0 0 rmoveto -107 callsubr endchar"]).subrs(0, &calls))),
        ("deep", font(1000, &Cff::new(&["-107 callsubr endchar", "-106 callsubr endchar"]).subrs(0, &deep))),
        ("long", font(1000, &long)),
        ("cid", font(1000, &cid(None, Some(em), Some(skew), ranges()))),
        ("cid-both", font(2048, &cid(Some(em), Some(half), None, ranges()))),
        (
            "cid-skew",
            font(
                1000,
                &cid(
                    Some(["1", "0", "0.5", "1", "0", "0"]),
                    Some(["5E-4", "0", "0", "0.002", "0.01", "0.02"]),
                    Some(skew),
                    ranges(),
                ),
            ),
        ),
        (
            "cid-one-em",
            font(1000, &cid(Some(["1", "0", "0", "1", "0", "0"]), Some(em), Some(half), vec![0, 0, 1, 1, 2])),
        ),
        ("cid-outside", font(1000, &cid(None, None, None, Be::new().u8(3).u16(1).u16(1).u8(0).u16(3).0))),
        ("matrix-default", font(2048, &with(em))),
        ("matrix-rounded", font(2048, &with(["0.00048828125", "0", "0", "4.8828E-4", "0", "0"]))),
        ("matrix-skew", font(1000, &with(skew))),
        ("matrix-zero", font(1000, &with(["0"; 6]))),
        // 桁の多い実数（std の読みの遅い道に入る）
        (
            "matrix-long",
            font(
                1000,
                &with([
                    "0.000499999999999999999999999999999999999999999999999999999999",
                    "0",
                    "0",
                    "6.0900646260688080112993392582881547470041048195480943608E-4",
                    "0",
                    "0",
                ]),
            ),
        ),
        ("matrix-huge", font(1000, &with(["1E300", "0", "0", "1E300", "0", "0"]))),
        ("kind-1", font(1000, &Cff { kind: Some(1), ..Cff::new(PROGRAMS) })),
        ("kind-2", font(1000, &Cff { kind: Some(2), ..Cff::new(&PROGRAMS[..4]) })),
    ]
}

/// 1 つの字形の手間がいちばん大きくなるように作った書体（種にはしない）：曲線の外の点を 65,536 点持つ字形を、行列つきの部品として
/// 15 段くり返し変形する。命令の数の上限まで曲線を描く CFF と、`roll` を重ねる CFF。
pub fn heaviest() -> Vec<(&'static str, Vec<u8>)> {
    // どの点も 2 バイトの差で動く（旗のくり返しは 1 点ずつ）
    let points = 65_536usize;
    let mut last = Be::new().i16(1).zeros(8).u16(0xffff).u16(0);
    last = (0..points).fold(last, |b, _| b.u8(0));
    last = (0..2 * points).fold(last, |b, k| b.i16(if k % 2 == 0 { 100 } else { -100 }));
    let glyphs: Vec<Vec<u8>> = (0..16)
        .map(|k| {
            if k == 15 {
                last.0.clone()
            } else {
                composite([0; 4], &[Part::at(k + 1, 1, 2).matrix(&[-12000, 9000, 8000, 16000])])
            }
        })
        .collect();
    let font = |cff: &Cff| FontBuilder::new(1000, &vec![(500, 0); cff.chars.len()]).with_cff(cff).build();
    let fill = |text: &str, n: usize| charstring(text).repeat(n);
    let curves = fill("1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 hvcurveto", 2_600);
    let rolls = [charstring(&"1 ".repeat(46)), fill("46 1 roll", 21_000)].concat();
    vec![
        ("turned", straight(&glyphs).with_glyf(&glyphs, true).build()),
        ("curves", font(&Cff { chars: vec![curves], ..Cff::new(&[]) })),
        ("rolls", font(&Cff { chars: vec![rolls], ..Cff::new(&[]) })),
    ]
}
