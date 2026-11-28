//! data: の URL の読み（sumie::fuzzing::data_url_ops）を通す。勘定が崩れたり、同じ入力で結果が違ったり、手間か確保が値の
//! 長さの式を超えたりしたら落とす（M3 の C7。ADR-172）。
#![no_main]

use libfuzzer_sys::fuzz_target;
use sumie::fuzzing::{Check, data_url_ops};

fuzz_target!(|data: &[u8]| {
    if let Check::Violation(what) = data_url_ops(data) {
        panic!("data_url：{what}");
    }
});
