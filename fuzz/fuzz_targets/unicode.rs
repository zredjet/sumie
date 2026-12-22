//! 字のまとまりの区切り・正準の分解と合成・大文字への写し（sumie::fuzzing::unicode_ops）を通す。区切りや NFC・NFD が、規則を逐語に
//! 書いた別の口と違ったり、くり返すと変わったり、手間と確保が `cost` の式を超えたり、勘定が崩れたりしたら落とす（M5 の単位 U）。
#![no_main]

use libfuzzer_sys::fuzz_target;
use sumie::fuzzing::{Check, unicode_ops};

fuzz_target!(|data: &[u8]| {
    let out = unicode_ops(data);
    if let Check::Violation(what) = out.check {
        panic!("unicode：{what}");
    }
    assert_eq!(out, unicode_ops(data), "unicode：同じ入力で結果が違う");
});
