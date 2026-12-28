//! 縦書きの送りと原点の読み（sumie::fuzzing::font_verticals）を、`vhea`・`vmtx`・`VORG` を持つ書体の種から通す。可変の書体の指定は
//! 入力の終わりの 20 バイトから作る。送り・原点・壊れた表の見分けが、仕様から別に書いた読み（sumie_testkit::font_gen::vert）と違ったり、
//! 手間が式の値を超えたりしたら落とす（M6 の単位 V1）。
#![no_main]

use std::collections::BTreeMap;
use std::sync::Arc;

use libfuzzer_sys::fuzz_target;
use sumie::fuzzing::{Check, VarAsk, VertAnswer, VertUnits, font_verticals};
use sumie::{Cancel, FontKey, FontSource};
use sumie_testkit::font_gen::naive::{Answer, varied};
use sumie_testkit::font_gen::naive_var::{Counts, Style, VarFace};
use sumie_testkit::font_gen::var::asks;
use sumie_testkit::font_gen::vert::{Units, VertFace, top_of};

struct Never;

impl Cancel for Never {
    fn cancelled(&self) -> bool {
        false
    }
}

/// 照らすときの文字の大きさと、書体の上と下の高さ（px）。
const AT: (f64, [f64; 2]) = (37.5, [33.0, 9.0]);

fuzz_target!(|data: &[u8]| {
    let source = FontSource { key: FontKey([7; 32]), data: Arc::new(data.to_vec()) };
    // 可変の書体の指定は 2 つだけ（座標そのものは `font_var` が見る）
    let asks = &asks(data)[..2];
    let list: Vec<VarAsk<'_>> = asks
        .iter()
        .map(|a| {
            let style = match a.style {
                Style::Normal => (0, 0.0),
                Style::Italic => (1, 0.0),
                Style::Oblique(v) => (2, v),
            };
            let (weight, stretch, size) = (a.weight, a.stretch, a.size);
            VarAsk { weight, stretch, style, size, optical: a.optical, substitute: a.substitute, settings: &a.settings }
        })
        .collect();
    let mut faces: BTreeMap<u32, VertFace> = BTreeMap::new();
    let mut look = |a: &VertAnswer<'_>| {
        let font = faces.entry(a.face).or_insert_with(|| VertFace::open(data, a.face).expect("登録できた書体"));
        let got = match a.units {
            VertUnits::FromHeights => Units::FromHeights,
            VertUnits::At { advance, origin } => Units::At(advance.into(), origin.into()),
            VertUnits::OverInk { advance, bearing } => Units::OverInk(advance.into(), bearing.into()),
        };
        assert_eq!((a.broken, got), (font.broken, font.units[usize::from(a.glyph)]), "字形 {}", a.glyph);
        let var = VarFace::open(data, a.face);
        let coords = var.as_ref().map(|v| v.coords(&asks[a.ask])).unwrap_or_default();
        let moved = coords.iter().any(|c| *c != 0);
        let mut counts = Counts::default();
        let outline = varied(data, a.face, a.glyph, &mut |g, points, contours| match &var {
            Some(v) if moved => v.moves(&mut counts, g, points, contours, &coords),
            _ => Some(vec![(0.0, 0.0); points.len()]),
        });
        let top = match &outline {
            Answer::Outline(path) => top_of(path),
            Answer::Unknown => return,
            _ => 0.0,
        };
        let want = font.place(a.glyph, AT.0, AT.1, top).expect("字形の数の内");
        let near = |a: f64, b: f64| (a - b).abs() <= 1e-9 * (1.0 + a.abs());
        assert_eq!(a.top, top, "字形 {} の上の端", a.glyph);
        assert!(near(a.placed[0], want[0]) && near(a.placed[1], want[1]), "字形 {}：{:?}、{want:?}", a.glyph, a.placed);
    };
    // 頭の字形と、入力の終わりの 2 バイトが決める所からの字形（記録の多い `VORG` の探し）
    let far = data.last_chunk().map_or(0, |b| u32::from(u16::from_be_bytes(*b)));
    for glyphs in [0..8, far..far + 4] {
        if let Check::Violation(what) = font_verticals(&source, None, &list, glyphs, AT, &Never, &mut look).check {
            panic!("font_vert：{what}");
        }
    }
});
