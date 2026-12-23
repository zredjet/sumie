//! 可変の書体の読み（sumie::fuzzing::font_variations）を、`fvar`・`avar`・`gvar`・`HVAR`・`MVAR` を持つ書体の種から通す。書体の指定は
//! 入力の終わりの 20 バイトから作る。座標・高さ・送り・輪郭が、仕様から別に書いた読み（sumie_testkit::font_gen::naive_var）と違ったり、
//! 読む順で変わったり、手間が 1 字形の上限を超えたりしたら落とす（M5 の単位 V）。
#![no_main]

use std::sync::Arc;

use libfuzzer_sys::fuzz_target;
use sumie::fuzzing::{Check, GlyphState, VarAsk, font_variations};
use sumie::{Cancel, FontKey, FontLimits, FontSet, FontSource};
use sumie_testkit::font_gen::naive::{Answer, Path, varied};
use sumie_testkit::font_gen::naive_var::{Counts, Style, VarFace};
use sumie_testkit::font_gen::var::asks;

struct Never;

impl Cancel for Never {
    fn cancelled(&self) -> bool {
        false
    }
}

fuzz_target!(|data: &[u8]| {
    let source = FontSource { key: FontKey([7; 32]), data: Arc::new(data.to_vec()) };
    let asks = asks(data);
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
    // 重い字形を並べた書体で 1 件が長くならないように、照らす字形を絞る
    let mut left = 1u64 << 25;
    let out = font_variations(&source, Some(0), &list, 0..24, &Never, &mut |g| {
        let o = &g.outline;
        if left < o.work + g.advance_work {
            return;
        }
        left -= o.work + g.advance_work;
        let font = VarFace::open(data, o.face).expect("軸のある書体だけが来る");
        let coords = font.coords(&asks[g.ask]);
        let moved = coords.iter().any(|c| *c != 0);
        assert_eq!(if moved { &coords[..] } else { &[] }, g.coords, "座標（{:?}）", asks[g.ask]);
        assert_eq!(font.heights(g.default_heights, &coords), g.heights.map(i128::from), "高さ");
        assert_eq!(font.advance(o.glyph, &coords), g.advance.map(i128::from), "字形 {} の送り", o.glyph);
        let mut counts = Counts::default();
        let want = varied(data, o.face, o.glyph, &mut |g, points, contours| {
            if moved {
                font.moves(&mut counts, g, points, contours, &coords)
            } else {
                Some(vec![(0.0, 0.0); points.len()])
            }
        });
        let got = match o.state {
            GlyphState::Read => Answer::Outline(Path { verbs: o.verbs.to_vec(), coords: o.coords.to_vec() }),
            GlyphState::Broken => Answer::Broken,
            GlyphState::TooComplex => Answer::TooMuch,
        };
        let same = got == want || want == Answer::Unknown || (want == Answer::NoTable && got == Answer::Broken);
        assert!(same, "字形 {}：{got:?}、読み直しは {want:?}", o.glyph);
    });
    if let Check::Violation(what) = out.check {
        panic!("font_var：{what}");
    }
    // 登録できた書体を可変とみるかどうかも、別に書いた読みと同じ
    if let Ok(set) = FontSet::new(std::slice::from_ref(&source), &FontLimits::default(), &Never) {
        let want = set.faces().iter().any(|f| f.index == 0) && VarFace::open(data, 0).is_some();
        assert_eq!(out.faces, usize::from(want), "可変の書体の数");
    }
});
