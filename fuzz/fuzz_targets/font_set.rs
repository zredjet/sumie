//! 書体の索引（`FontSet::new` が読む名前・寸法・持つ字の範囲。sumie::fuzzing::font_set）を通す。入力を、壊れていない書体の前と後ろに
//! 置いて集まりにする。索引が別の書き方で読み直した値と違ったり、ファイルを並べて中身が変わったり、勘定が崩れたり、手間がファイルの
//! 数の式を超えたり、壊れていない書体が登録されなかったりしたら落とす（M5 の単位 F）。
#![no_main]

use std::sync::{Arc, LazyLock};

use libfuzzer_sys::fuzz_target;
use sumie::fuzzing::{Check, font_set};
use sumie::{FontKey, FontSource};

static GOOD: LazyLock<Arc<Vec<u8>>> =
    LazyLock::new(|| Arc::new(sumie_testkit::font_gen::named_font("Good", "Regular", 400).build()));

fuzz_target!(|data: &[u8]| {
    let file = Arc::new(data.to_vec());
    let sources = [
        FontSource { key: FontKey([1; 32]), data: file.clone() },
        FontSource { key: FontKey([2; 32]), data: GOOD.clone() },
        FontSource { key: FontKey([3; 32]), data: file },
    ];
    let out = font_set(&sources);
    if let Check::Violation(what) = out.check {
        panic!("font_set：{what}");
    }
    assert!(out.faces >= 1, "壊れていない書体が登録されない");
});
