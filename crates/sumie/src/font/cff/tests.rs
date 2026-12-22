//! `CFF ` と Type 2 の命令の並びの試験。値は、手で求めたものと、同じ書体を CoreText に描かせたもの（違うものはそう書く）。

#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use sumie_testkit::font_gen::glyph::{Cff as Font, CffPart, Matrix, charstring};
use sumie_testkit::font_gen::outline_seeds::ACCENTS;
use sumie_testkit::font_gen::{Be, FontBuilder};

use super::*;
use crate::cancel::Never;
use crate::fuzzing::{Check, GlyphState, font_outlines};
use std::sync::Arc;
use sumie_testkit::font_gen::naive::text;

/// `g` 番の字形の、状態と書体の単位の輪郭。
fn draw(file: &[u8], upem: u16, g: u16) -> (GlyphState, String) {
    let source = crate::FontSource { key: crate::FontKey([0; 32]), data: Arc::new(file.to_vec()) };
    let mut got = None;
    let one = u32::from(g)..u32::from(g) + 1;
    let out = font_outlines(&source, None, one, &Never, &mut |o| got = Some((o.state, text(o.verbs, o.coords, upem))));
    assert_eq!((out.check, out.glyphs), (Check::Ok, 1));
    got.unwrap()
}

fn read(font: &Font, upem: u16, g: u16) -> (GlyphState, String) {
    let metrics = vec![(500, 0); font.chars.len()];
    draw(&FontBuilder::new(upem, &metrics).with_cff(font).build(), upem, g)
}

/// 副手続き 0〜3 を持つ書体の、1 つの命令の並び。
fn run(program: &str) -> (GlyphState, String) {
    let subrs = [
        "100 200 rmoveto 300 hlineto 400 vlineto return",
        "100 200 rmoveto 300 hlineto 400 vlineto",
        "100 200 rmoveto 300 hlineto 400 vlineto endchar",
        "-104 callsubr",
    ];
    read(&Font::new(&[program]).subrs(0, &subrs).globals(&["1 2 rmoveto 3 hlineto return"]), 1000, 0)
}

#[track_caller]
fn ok(program: &str, want: &str) {
    assert_eq!(run(program), (GlyphState::Read, want.into()), "{program}");
}

#[track_caller]
fn broken(program: &str) {
    assert_eq!(run(program), (GlyphState::Broken, String::new()), "{program}");
}

/// 線と曲線の命令（引数の並びは技術ノート 5177 の 4.1）。
#[test]
fn lines_and_curves() {
    ok("100 200 rmoveto 1 2 3 4 rlineto endchar", "M 100 200 L 101 202 L 104 206 Z");
    ok("1 hmoveto 1 2 3 hlineto 4 5 vlineto endchar", "M 1 0 L 2 0 L 2 2 L 5 2 L 5 6 L 10 6 Z");
    ok("100 200 rmoveto 10 20 30 40 50 60 rrcurveto endchar", "M 100 200 C 110 220 140 260 190 320 Z");
    ok("0 vmoveto 1 2 3 4 5 6 7 8 rcurveline endchar", "M 0 0 C 1 2 4 6 9 12 L 16 20 Z");
    ok("0 vmoveto 1 2 3 4 5 6 7 8 rlinecurve endchar", "M 0 0 L 1 2 C 4 6 9 12 16 20 Z");
    // 余りの 1 つは、1 本目の始めの向きのずれ
    ok("0 vmoveto 9 1 2 3 4 1 2 3 4 vvcurveto endchar", "M 0 0 C 9 1 11 4 11 8 C 11 9 13 12 13 16 Z");
    ok("0 vmoveto 9 1 2 3 4 1 2 3 4 hhcurveto endchar", "M 0 0 C 1 9 3 12 7 12 C 8 12 10 15 14 15 Z");
    // 横に始まって縦に終わり、次は縦に始まって横に終わる。余りの 1 つは、終わりの曲線の終わりのずれ
    ok("0 vmoveto 1 2 3 4 5 6 7 8 9 hvcurveto endchar", "M 0 0 C 1 0 3 3 3 7 C 3 12 9 19 17 28 Z");
    ok("0 vmoveto 1 2 3 4 9 vhcurveto endchar", "M 0 0 C 0 1 2 4 6 13 Z");
    for wrong in [
        "1 2 3 rlineto",
        "hlineto",
        "1 2 3 4 5 rrcurveto",
        "1 2 3 4 5 6 7 rrcurveto",
        "1 2 3 4 5 6 rcurveline",
        "1 2 3 4 5 6 7 8 9 rcurveline",
        "1 2 3 4 5 6 rlinecurve",
        "1 2 3 4 5 6 7 rlinecurve",
        "1 2 3 vvcurveto",
        "1 2 3 4 5 6 hhcurveto",
        "1 2 3 4 5 6 hvcurveto",
        "1 vhcurveto",
    ] {
        broken(&format!("0 0 rmoveto {wrong} endchar"));
    }
}

/// flex は、いつも曲線 2 つ。値は CoreText と同じ。
#[test]
fn flexes() {
    let from = |rest: &str, want: &str| ok(&format!("100 200 rmoveto {rest} endchar"), &format!("M 100 200 {want} Z"));
    from("10 20 30 40 50 60 70 hflex", "C 110 200 130 230 170 230 C 220 230 280 200 350 200");
    from("10 20 30 40 50 60 70 80 90 hflex1", "C 110 220 140 260 190 260 C 250 260 320 340 410 200");
    // 縦に大きく動けば d6 は縦、横に大きく動けば横
    from("10 20 30 40 50 60 70 80 90 95 11 flex1", "C 110 220 140 260 190 320 C 260 400 350 495 100 506");
    from("20 10 40 30 60 50 80 70 95 90 11 flex1", "C 120 210 160 240 220 290 C 300 360 395 450 406 200");
    from("10 20 30 40 50 60 70 80 90 95 11 12 50 flex", "C 110 220 140 260 190 320 C 260 400 350 495 361 507");
    broken("0 0 rmoveto 1 2 3 4 5 6 hflex endchar");
    broken("0 0 rmoveto 1 2 3 4 5 6 7 8 9 10 11 12 flex endchar");
}

/// 副手続きと、並びの終わり方。
#[test]
fn calls_and_ends() {
    let body = "M 100 200 L 400 200 L 400 600";
    for program in
        ["-107 callsubr endchar", "-107 callsubr", "-106 callsubr endchar", "-105 callsubr 5 hlineto endchar"]
    {
        ok(program, &format!("{body} Z"));
    }
    ok("-107 callsubr 5 hlineto endchar 6 vlineto", &format!("{body} L 405 600 Z"));
    ok("-107 callgsubr 4 vlineto endchar", "M 1 2 L 4 2 L 4 6 Z");
    ok("1 2 rmoveto 3 hlineto return 4 vlineto endchar", "M 1 2 L 4 2 Z");
    broken("-103 callsubr endchar");
    broken("-108 callsubr endchar");
    broken("callsubr endchar");
    // 自分を呼ぶ
    assert_eq!(run("-104 callsubr endchar"), (GlyphState::TooComplex, String::new()));
    // 副手続きの番号の偏り：1,240 個から 1,131
    let mut font = Font::new(&["-1131 callsubr endchar", "108 callsubr endchar"]);
    font.parts[0].subrs = vec![charstring("return"); 1240];
    font.parts[0].subrs[0] = charstring("1 2 rmoveto 3 hlineto return");
    font.parts[0].subrs[1239] = charstring("4 5 rmoveto 6 hlineto return");
    assert_eq!(read(&font, 1000, 0), (GlyphState::Read, "M 1 2 L 4 2 Z".into()));
    assert_eq!(read(&font, 1000, 1), (GlyphState::Read, "M 4 5 L 10 5 Z".into()));
}

/// 幅・移動・hint。何も描かない移動は残らず、移動なしの線は原点から。
#[test]
fn widths_moves_and_hints() {
    ok("77 100 200 rmoveto 3 hlineto endchar", "M 100 200 L 103 200 Z");
    ok("77 200 vmoveto 3 hlineto endchar", "M 0 200 L 3 200 Z");
    ok("77 100 hmoveto 3 hlineto endchar", "M 100 0 L 103 0 Z");
    ok("77 endchar", "");
    ok("77 10 20 hstem 1 2 rmoveto 3 hlineto endchar", "M 1 2 L 4 2 Z");
    ok("100 200 rmoveto 50 60 rmoveto 3 hlineto 1 2 rmoveto endchar", "M 150 260 L 153 260 Z");
    ok("300 hlineto 400 vlineto endchar", "M 0 0 L 300 0 L 300 400 Z");
    // 幅は 1 つ目だけ。余りの引数は壊れている（CoreText は余りがあっても描く）
    broken("1 2 rmoveto 3 hlineto 77 1 2 rmoveto 5 hlineto endchar");
    broken("1 77 1 2 rmoveto 5 hlineto endchar");
    broken("100 rmoveto 5 hlineto endchar");
    // 縦 4 本と、書いていない横 4 本で 1 バイト。もう 1 本で 2 バイト
    let hints = "10 20 10 20 10 20 10 20 hstemhm";
    ok(&format!("{hints} 1 2 3 4 5 6 7 8 hintmask #15 1 2 rmoveto 3 hlineto endchar"), "M 1 2 L 4 2 Z");
    ok(&format!("{hints} 1 2 3 4 5 6 7 8 9 10 cntrmask #1515 1 2 rmoveto 3 hlineto endchar"), "M 1 2 L 4 2 Z");
    broken("10 20 hstemhm hintmask");
}

/// 計算の命令（値は 16.16。丸めは、いちばん近い数へ）。
#[test]
fn arithmetic() {
    let x =
        |program: &str, want: &str| ok(&format!("0 vmoveto {program} hlineto endchar"), &format!("M 0 0 L {want} 0 Z"));
    // 21845 ÷ 65536 × 300
    x("1 3 div 300 mul", "99.998474");
    x("-1 3 div 300 mul", "-99.998474");
    x("2 3 div 3 mul", "2.000015");
    x("-7 2 div", "-3.5");
    x("7 -2 div", "-3.5");
    x("2 sqrt 100 mul", "141.421509");
    x("random 100 mul", "50");
    x("3 5 sub abs 4 add neg", "-6");
    x("10 20 3 4 ifelse", "10");
    x("10 20 4 3 ifelse", "20");
    x("10 20 3 3 ifelse", "10");
    x("5 5 eq 3 0 or add 1 0 and add 0 not add", "3");
    x("77 31 put 31 get 30 get add", "77");
    x("1 2 exch drop", "2");
    x("4 dup mul", "16");
    ok("0 vmoveto 1 2 3 4 3 1 roll rlineto endchar", "M 0 0 L 1 4 L 3 7 Z");
    ok("0 vmoveto 1 2 3 4 3 -1 roll rlineto endchar", "M 0 0 L 1 3 L 5 5 Z");
    ok("0 vmoveto 1 2 0 7 roll rlineto endchar", "M 0 0 L 1 2 Z");
    ok("0 vmoveto 7 8 1 index -1 index rlineto endchar", "M 0 0 L 7 8 L 14 15 Z");
    ok("0 vmoveto 32767 32767 mul hlineto endchar", "M 0 0 L 32767.999985 0 Z");
    for wrong in
        ["1 0 div", "-1 sqrt", "1 32 put 5", "-1 get", "1 5 index", "1 2 3 1 roll", "1 2 -1 1 roll", "add", "#0c01"]
    {
        broken(&format!("0 vmoveto {wrong} hlineto endchar"));
    }
}

/// 上限：引数 48・副手続き 10 段・命令と数の合計。
#[test]
fn limits() {
    let ones = |n: usize| format!("0 vmoveto {}hlineto endchar", "1 ".repeat(n));
    assert_eq!(run(&ones(48)).0, GlyphState::Read);
    assert_eq!(run(&ones(49)), (GlyphState::TooComplex, String::new()));
    let deep: Vec<String> = (0..10).map(|k| format!("{} callsubr return", k + 1 - 107)).collect();
    let deep: Vec<&str> = deep.iter().map(String::as_str).chain(["1 2 rlineto return"]).collect();
    let font = Font::new(&["-106 callsubr endchar", "-107 callsubr endchar"]).subrs(0, &deep);
    assert_eq!(read(&font, 1000, 0), (GlyphState::Read, "M 0 0 L 1 2 Z".into()));
    assert_eq!(read(&font, 1000, 1).0, GlyphState::TooComplex);
    let steps = usize::try_from(MAX_STEPS).unwrap();
    let long = |n: usize| "hstem ".repeat(n - 1) + "endchar";
    assert_eq!(run(&long(steps)).0, GlyphState::Read);
    assert_eq!(run(&long(steps + 1)).0, GlyphState::TooComplex);
}

/// 古い合成：土台は原点、アクセントは書いてあるずらし。前に描いた分も、前の位置も効かない。
#[test]
fn old_accents() {
    // 字形 k の文字列の番号は k + 1（! は 2、" は 3）
    let count = u16::try_from(ACCENTS.len()).unwrap();
    let charset = Some((1..count).fold(Be::new().u8(0), |b, k| b.u16(k + 1)).0);
    let font = Font { charset, ..Font::new(ACCENTS) };
    let (base, accent) = ("M 10 20 L 40 20 L 40 60 Z", "M 507 509 L 567 509 L 567 579 Z");
    let both = format!("{base} {accent}");
    assert_eq!(read(&font, 1000, 3), (GlyphState::Read, both.clone()));
    assert_eq!(read(&font, 1000, 4).1, format!("{base} M 507.5 509 L 567.5 509 L 567.5 579 Z"));
    assert_eq!(read(&font, 1000, 5), (GlyphState::Read, format!("M 100 200 L 105 200 L 105 206 Z {both}")));
    // 字形のない字・中でもう 1 度の合成・番号の外・数が足りない
    for g in 6..10 {
        assert_eq!(read(&font, 1000, g), (GlyphState::Broken, String::new()), "{g}");
    }
    let select = Some(vec![0; 1 + ACCENTS.len()]);
    assert_eq!(read(&Font { select, ..font }, 1000, 3).0, GlyphState::Broken);
}

/// StandardEncoding の端（技術ノート 5176 の付録 B）。
#[test]
fn standard_encoding() {
    let want = [
        (31, None),
        (32, Some(1)),
        (65, Some(34)),
        (126, Some(95)),
        (127, None),
        (161, Some(96)),
        (175, Some(110)),
        (176, None),
        (177, Some(111)),
        (180, Some(114)),
        (181, None),
        (182, Some(115)),
        (189, Some(122)),
        (191, Some(123)),
        (193, Some(124)),
        (200, Some(131)),
        (201, None),
        (203, Some(133)),
        (208, Some(137)),
        (225, Some(138)),
        (227, Some(139)),
        (235, Some(143)),
        (241, Some(144)),
        (245, Some(145)),
        (251, Some(149)),
        (255, None),
    ];
    for (code, sid) in want {
        assert_eq!(standard_sid(code), sid, "{code}");
    }
    assert_eq!((0..=255u8).filter(|&c| standard_sid(c).is_some()).count(), 149);
}

const SQUARE: &str = "100 200 rmoveto 300 hlineto 400 vlineto endchar";

/// 行列の読み。`Some` は、書体の単位の座標（× 1/upem）の答え。注のないものは CoreText と同じ。
#[test]
fn matrices() {
    let same = "M 100 200 L 400 200 L 400 600 Z";
    let half = "M 50 100 L 200 100 L 200 300 Z";
    let flat = |a: &'static str| Some([a, "0", "0", a, "0", "0"]);
    let alone: [(u16, Option<Matrix>, &str); 16] = [
        (1000, None, same),
        (2048, None, same),
        (1000, flat("0.001"), same),
        // 仕様の既定は「書いていない」と同じ
        (2048, flat("0.001"), same),
        // 1/2048 と 1/1792 の丸めた書き方
        (2048, flat("4.8828E-4"), same),
        (2048, flat("0.000488"), same),
        (1792, flat("0.000558036"), same),
        (1000, flat("0.0005"), half),
        (1000, flat("0.01"), "M 1000 2000 L 4000 2000 L 4000 6000 Z"),
        (1000, Some(["0.001", "0", "0.0002", "0.001", "0", "0"]), "M 140 200 L 440 200 L 520 600 Z"),
        (1000, Some(["0.001", "0", "0", "0.001", "0.05", "0.02"]), "M 150 220 L 450 220 L 450 620 Z"),
        (1000, Some(["-0.001", "0", "0", "0.001", "0", "0"]), "M -100 200 L -400 200 L -400 600 Z"),
        (1000, flat("1"), same),
        (1000, flat("1E30"), same),
        // つぶれる行列（CoreText は何も描かない）
        (1000, flat("0"), same),
        (1000, Some(["0.001", "0", "0", "0", "0", "0"]), same),
    ];
    for (upem, matrix, want) in alone {
        let font = Font { matrix, ..Font::new(&[SQUARE]) };
        assert_eq!(read(&font, upem, 0), (GlyphState::Read, want.into()), "{upem} {matrix:?}");
    }
    let cid = [
        (1000, None, None, same),
        (1000, None, flat("0.001"), same),
        (2048, None, flat("0.001"), same),
        (1000, None, flat("0.0005"), half),
        (1000, flat("0.0005"), None, half),
        (1000, flat("0.001"), flat("0.001"), same),
        (1000, flat("0.001"), flat("1"), same),
        (1000, flat("0.001"), flat("0.5"), half),
        // CoreText は 1,000 倍にする
        (1000, flat("1"), flat("0.001"), same),
    ];
    for (upem, matrix, part, want) in cid {
        let parts = vec![CffPart { matrix: part, subrs: Vec::new() }];
        let font = Font { matrix, parts, select: Some(vec![0, 0]), ..Font::new(&[SQUARE]) };
        assert_eq!(read(&font, upem, 0), (GlyphState::Read, want.into()), "{upem} {matrix:?} {part:?}");
    }
}

/// CID の書体は、字形ごとの FD の副手続きと行列を使う（FDSelect の形 0 と 3）。
#[test]
fn font_dicts() {
    let parts = vec![
        CffPart { matrix: None, subrs: vec![charstring("30 hlineto return")] },
        CffPart {
            matrix: Some(["0.0005", "0", "0", "0.0005", "0", "0"]),
            subrs: vec![charstring("50 vlineto return")],
        },
    ];
    let font = |select: Vec<u8>| Font {
        parts: parts.clone(),
        select: Some(select),
        ..Font::new(&["10 20 rmoveto -107 callsubr endchar"; 4])
    };
    let (one, two) = ("M 10 20 L 40 20 Z", "M 5 10 L 5 35 Z");
    let ranges = Be::new().u8(3).u16(2).u16(0).u8(0).u16(3).u8(1).u16(4).0;
    for (select, want) in [(vec![0, 0, 1, 1, 0], [one, two, two, one]), (ranges, [one, one, one, two])] {
        let font = font(select);
        for (g, want) in (0u16..).zip(want) {
            assert_eq!(read(&font, 1000, g), (GlyphState::Read, want.into()), "{g}");
        }
    }
    // FD がない・範囲の前と後ろ・決まっていない形
    let outside = Be::new().u8(3).u16(1).u16(1).u8(0).u16(3).0;
    for (select, g) in [(vec![0, 9, 0, 0, 0], 0), (outside.clone(), 0), (outside, 3), (vec![1, 0, 0, 0, 0], 0)] {
        assert_eq!(read(&font(select), 1000, g).0, GlyphState::Broken);
    }
}

/// DICT の数の書き方（技術ノート 5176 の表 3 と表 5 の例）。
#[test]
fn dict_numbers() {
    let b = Budget::new(crate::error::Stage::Build, u64::MAX, u64::MAX, &Never);
    let kind = |d: &[u8]| {
        let mut steps = Steps { budget: &b, left: MAX_STEPS };
        match Dict::read(&mut steps, &[d, &[12, 6]].concat()) {
            Ok(d) => d.kind,
            Err(_) => None,
        }
    };
    let want: [(&[u8], f64); 13] = [
        (&[0x8b], 0.0),
        (&[0xef], 100.0),
        (&[0x27], -100.0),
        (&[0xfa, 0x7c], 1000.0),
        (&[0xfe, 0x7c], -1000.0),
        (&[0x1c, 0x27, 0x10], 10000.0),
        (&[0x1c, 0xd8, 0xf0], -10000.0),
        (&[0x1d, 0x00, 0x01, 0x86, 0xa0], 100_000.0),
        (&[0x1d, 0xff, 0xfe, 0x79, 0x60], -100_000.0),
        (&[0x1e, 0xe2, 0xa2, 0x5f], -2.25),
        (&[0x1e, 0x0a, 0x14, 0x05, 0x41, 0xc3, 0xff], 0.140541E-3),
        (&[0xf7, 0x00], 108.0),
        (&[0xfe, 0xff], -1131.0),
    ];
    for (d, v) in want {
        assert_eq!(kind(d), Some(v), "{d:x?}");
    }
    // 決まっていない頭・途中で切れた数・字にならない実数・有限でない実数
    for d in [
        &[22u8][..],
        &[31],
        &[255],
        &[0x1d, 0, 0],
        &[0x1e, 0x12],
        &[0x1e, 0xdf],
        &[0x1e, 0xff],
        &[0x1e, 0x1b, 0x99, 0x9f],
    ] {
        assert_eq!(kind(d), None, "{d:x?}");
    }
}
