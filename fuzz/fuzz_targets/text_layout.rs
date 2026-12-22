//! 文字の位置（sumie::fuzzing::text_layout_ops：字への割り当て・並べ方・`text-anchor`・`textLength`）を通す。段 × 字の素朴な求め方と
//! 違ったり、数が有限でなくなったり、かけらにすき間ができたり、手間と確保が `cost` の式を超えたり、勘定が崩れたりしたら落とす（M5 の
//! 単位 L）。
#![no_main]

use libfuzzer_sys::fuzz_target;
use sumie::fuzzing::{Check, text_layout_ops};

fuzz_target!(|data: &[u8]| {
    let out = text_layout_ops(data);
    if let Check::Violation(what) = out.check {
        panic!("text_layout：{what}");
    }
    assert_eq!(out, text_layout_ops(data), "text_layout：同じ入力で結果が違う");
});
