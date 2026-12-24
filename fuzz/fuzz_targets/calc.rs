//! 数学の関数の計算（`calc()`・`min()`・`round()`・`sin()` など）を、素朴な別の評価（sumie_testkit::calc_gen）と照らす
//! （sumie::fuzzing::calc_value。M7 の単位 K）。答えがいつも有限なことも見る。
#![no_main]

use libfuzzer_sys::fuzz_target;
use sumie::fuzzing::calc_value;
use sumie_testkit::calc_gen::{compare, made};

fuzz_target!(|data: &[u8]| {
    let m = made(data);
    if let Some(why) = compare(&m, calc_value) {
        panic!("calc：{why}：{}\n{:?}", m.text, m.want);
    }
});
