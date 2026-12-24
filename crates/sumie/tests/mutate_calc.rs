//! 数学の関数の計算を、素朴な別の評価と照らす（M7 の単位 K）：種を固定した乱数で式を作り（`sumie_testkit::calc_gen`。ファズの
//! `calc` と同じ生成器）、読めるかどうか・型・値（誤差の幅の中か）と、割合の 3 通りの読み方が揃うことを確かめる。
#![allow(clippy::panic, clippy::disallowed_macros, clippy::disallowed_methods, clippy::arithmetic_side_effects)]

use sumie::fuzzing::calc_value;
use sumie_testkit::calc_gen::{Want, compare, made};

#[test]
fn formulas_match_the_plain_evaluation() {
    let mut rng = sumie_testkit::chacha::ChaCha::from_u64(0x5eed_0701);
    let n = std::env::var("SUMIE_CALC_RUNS").ok().and_then(|v| v.parse().ok()).unwrap_or(40_000usize);
    let mut kinds = [0usize; 4];
    for i in 0..n {
        let mut bytes = vec![0u8; 8 + rng.next_u32() as usize % 200];
        rng.fill(&mut bytes);
        let m = made(&bytes);
        if let Some(why) = compare(&m, calc_value) {
            panic!("{i} 件目：{why}：{}\n{:?}（答え {:?}）", m.text, m.want, calc_value(m.text.as_bytes(), 3));
        }
        kinds[match m.want {
            Want::Value(..) => 0,
            Want::Kind(_) => 1,
            Want::Bad => 2,
            Want::Unsure => 3,
        }] += 1;
    }
    // 値まで比べた件と、読めない式が十分にある
    assert!(kinds[0] * 3 > n && kinds[2] * 20 > n, "{kinds:?}");
}
