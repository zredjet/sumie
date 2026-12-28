//! 飾りの線と基準線（sumie::fuzzing::decor_ops）を通す。答えが有限でなかったり、墨の範囲や残した矩形が別の書き方と違ったり、手間と確保が
//! `cost` の式を超えたり、勘定が崩れたりしたら落とす（M6 の単位 D）。
#![no_main]

use libfuzzer_sys::fuzz_target;
use sumie::fuzzing::{Check, decor_ops};

fuzz_target!(|data: &[u8]| {
    let out = decor_ops(data);
    if let Check::Violation(what) = out.check {
        panic!("decor：{what}");
    }
    assert_eq!(out, decor_ops(data), "decor：同じ入力で結果が違う");
});
