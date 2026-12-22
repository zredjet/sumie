//! 字形の輪郭の読み（sumie::fuzzing::font_outlines）を、`glyf`・`loca` を持つ書体の種から通す。同じ字形が 2 度目に違う輪郭になったり、
//! 手間が 1 字形の上限を超えたり、輪郭の形が崩れたり、仕様から別に書いた読み（sumie_testkit::font_gen::naive）と違ったりしたら
//! 落とす（M5 の単位 G）。
#![no_main]

use std::sync::Arc;

use libfuzzer_sys::fuzz_target;
use sumie::fuzzing::{Check, GlyphState, font_outlines};
use sumie::{Cancel, FontKey, FontSource};
use sumie_testkit::font_gen::naive::{self, Answer, Path};

struct Never;

impl Cancel for Never {
    fn cancelled(&self) -> bool {
        false
    }
}

fuzz_target!(|data: &[u8]| {
    let source = FontSource { key: FontKey([7; 32]), data: Arc::new(data.to_vec()) };
    // 重い字形を並べた書体で 1 件が長くならないように、読む字形を絞る（種の字形は全部入る）
    let mut left = 1u64 << 25;
    let out = font_outlines(&source, Some(0), 0..80, &Never, &mut |g| {
        if left < g.work {
            return;
        }
        left -= g.work;
        let want = naive::outline(data, g.face, g.glyph);
        let got = match g.state {
            GlyphState::Read => Answer::Outline(Path { verbs: g.verbs.to_vec(), coords: g.coords.to_vec() }),
            GlyphState::Broken => Answer::Broken,
            GlyphState::TooComplex => Answer::TooMuch,
        };
        assert!(want == Answer::Unknown || got == want, "字形 {}：{got:?}、読み直しは {want:?}", g.glyph);
    });
    if let Check::Violation(what) = out.check {
        panic!("font_glyf：{what}");
    }
});
