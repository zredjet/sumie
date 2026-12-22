//! 字の引き（`cmap` の形 0・4・6・12・13・14 と、書体が字を持つか。sumie::fuzzing::font_cmap）を通す。引いた字形・異体字の組・持つか
//! どうかが、区切りを頭から順に読む別の書き方の答えと違ったり、勘定が崩れたりしたら落とす（M5 の単位 F）。
#![no_main]

use std::sync::Arc;

use libfuzzer_sys::fuzz_target;
use sumie::fuzzing::{Check, font_cmap};
use sumie::{FontKey, FontSource};

fuzz_target!(|data: &[u8]| {
    let source = FontSource { key: FontKey([7; 32]), data: Arc::new(data.to_vec()) };
    if let Check::Violation(what) = font_cmap(&source).check {
        panic!("font_cmap：{what}");
    }
});
