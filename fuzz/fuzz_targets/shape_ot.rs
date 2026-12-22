//! OpenType の組版（GDEF・GSUB・GPOS・`kern`。sumie::fuzzing::shape_ot）を通す。入力の終わりの 20 バイトが字の並び・feature・座標を
//! 決め、その前が書体のファイル。字形の数・歩数・手間が頭打ちを超えたり、まとまりの順が崩れたり、勘定が崩れたり、2 度目に違う
//! 字形になったりしたら落とす（M5 の単位 O）。
#![no_main]

use std::sync::Arc;

use libfuzzer_sys::fuzz_target;
use sumie::fuzzing::{Check, OT_TAIL, shape_ot};
use sumie::{FontKey, FontLimits, FontSet, FontSource, Never};

fuzz_target!(|data: &[u8]| {
    let Some((file, tail)) = data.split_last_chunk::<OT_TAIL>() else { return };
    let source = [FontSource { key: FontKey([1; 32]), data: Arc::new(file.to_vec()) }];
    let Ok(fonts) = FontSet::new(&source, &FontLimits::DEFAULT, &Never) else { return };
    if fonts.is_empty() {
        return;
    }
    let out = shape_ot(&fonts, tail, &Never);
    if let Check::Violation(what) = out.check {
        panic!("shape_ot：{what}");
    }
    assert_eq!(shape_ot(&fonts, tail, &Never), out, "2 度目に違う字形になった");
});
