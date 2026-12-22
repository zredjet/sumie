//! フォントの集まりを作る段と、基本の表・可変の差分の置き場の読み（sumie::fuzzing::font_sfnt）を通す。同じ入力で集まりが
//! 違ったり、勘定が崩れたり、手間が書体の数の式を超えたり、表の範囲・送り・差分が、別の書き方で読み直した値と違ったりしたら
//! 落とす（M5 の単位 N）。
#![no_main]

use std::sync::Arc;

use libfuzzer_sys::fuzz_target;
use sumie::fuzzing::{Check, font_sfnt};
use sumie::{FontKey, FontSource};

fuzz_target!(|data: &[u8]| {
    let source = FontSource { key: FontKey([7; 32]), data: Arc::new(data.to_vec()) };
    if let Check::Violation(what) = font_sfnt(&source).check {
        panic!("font_sfnt：{what}");
    }
});
