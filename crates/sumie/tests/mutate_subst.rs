//! `var()`・`attr()`・`env()` の展開を、素朴な別の実装と照らす（M7 の単位 V・A）：種を固定した乱数で、展開する関数のある文書と、値を直に
//! 書いた文書の組（`sumie_testkit::var_gen`。ファズの `subst` と同じ生成器）を作り、絵が 1 画素も違わないこと・見積もり ≥ 実際・勘定を確かめる。
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing
)]

use sumie::fuzzing::{Check, build_ops, document_parse, same_pixels};

fn seeds() -> Vec<Vec<u8>> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/seeds/subst");
    let mut names: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
    names.sort();
    names.iter().map(|p| std::fs::read(p).unwrap()).collect()
}

#[test]
fn expansion_matches_the_plain_document() {
    compare(0x5eed_0700, sumie_testkit::var_gen::pair);
}

#[test]
fn attributes_match_the_plain_document() {
    compare(0x5eed_0701, sumie_testkit::var_gen::pair_with_attrs);
}

/// 種のバイト列から、展開の要る文書と、値を直に書いた文書の組を作る口。
type Pair = fn(&[u8]) -> (Vec<u8>, Vec<u8>);

fn compare(seed: u64, pair: Pair) {
    let mut rng = sumie_testkit::chacha::ChaCha::from_u64(seed);
    let mut inputs = seeds();
    assert!(!inputs.is_empty());
    let n = std::env::var("SUMIE_SUBST_RUNS").ok().and_then(|v| v.parse().ok()).unwrap_or(1500);
    for _ in 0..n {
        let len = 40 + (rng.next_u32() as usize % 600);
        let mut bytes = vec![0u8; len];
        rng.fill(&mut bytes);
        inputs.push(bytes);
    }
    let mut used = 0usize;
    for (i, bytes) in inputs.iter().enumerate() {
        let (var, plain) = pair(bytes);
        let show = || format!("{i} 件目\n{}\n{}", String::from_utf8_lossy(&var), String::from_utf8_lossy(&plain));
        assert_eq!(same_pixels(&var, &plain), Check::Ok, "{}", show());
        used += usize::from(var.windows(5).any(|w| w == b"<use ") && plain.windows(5).any(|w| w == b"<rect"));
        if i % 8 == 0 {
            assert_eq!(document_parse(&var).check, Check::Ok, "{}", show());
            assert_eq!(build_ops(&var).check, Check::Ok, "{}", show());
        }
    }
    assert!(used * 3 >= inputs.len(), "use と図形のある件 {used}/{}", inputs.len());
}
