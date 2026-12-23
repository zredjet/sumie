//! 双方向の段と見た目の順（sumie::fuzzing::bidi_ops）を通す。UAX #9 の規則を逐語に当てる別の口と違ったり、手間と確保が `cost` の式を
//! 超えたり、勘定が崩れたりしたら落とす（M6 の単位 B）。
#![no_main]

use libfuzzer_sys::fuzz_target;
use sumie::fuzzing::{Check, bidi_ops};

fuzz_target!(|data: &[u8]| {
    let out = bidi_ops(data);
    if let Check::Violation(what) = out.check {
        panic!("bidi：{what}");
    }
    assert_eq!(out, bidi_ops(data), "bidi：同じ入力で結果が違う");
});
