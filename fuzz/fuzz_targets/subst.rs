//! `var()`・`attr()`・`env()` のある文書と、素朴な別の実装で値を直に書いた文書（sumie_testkit::var_gen）の絵が、1 画素も違わないこと
//! （sumie::fuzzing::same_pixels。M7 の単位 V・A）。読む段と木を作る段の勘定・見積もり ≥ 実際も見る。
#![no_main]

use libfuzzer_sys::fuzz_target;
use sumie::fuzzing::{Check, build_ops, document_parse, same_pixels};
use sumie_testkit::var_gen::{pair, pair_with_attrs};

fuzz_target!(|data: &[u8]| {
    for (var, plain) in [pair(data), pair_with_attrs(data)] {
        let checks = [
            ("document", document_parse(&var).check),
            ("tree", build_ops(&var).check),
            ("subst", same_pixels(&var, &plain)),
        ];
        for (stage, check) in checks {
            if let Check::Violation(what) = check {
                let (var, plain) = (String::from_utf8_lossy(&var), String::from_utf8_lossy(&plain));
                panic!("subst（{stage}）：{what}\n{var}\n{plain}");
            }
        }
    }
});
