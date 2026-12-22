#![allow(clippy::disallowed_macros)]

use super::*;

/// 境（9 px・36 px）とその外・間。1/24 = 2730.67、1/32 = 2048（16.16）。
#[test]
fn bold_follows_the_size_on_screen() {
    let bold = |px| synth_amount(marks::EMBOLDEN, px).bold;
    for (px, want) in [(0.0, 2731), (1.0, 2731), (9.0, 2731), (36.0, 2048), (1e6, 2048), (22.5, 2389), (18.0, 2503)] {
        assert_eq!(bold(px), want, "{px} px");
    }
    assert!(bold(9.1) < 2731 && bold(35.9) > 2048);
}

#[test]
fn marks_choose_what_is_synthesized() {
    assert_eq!(synth_amount(0, 16.0), Synth { slant: 0, bold: 0 });
    assert_eq!(synth_amount(marks::SLANT, 16.0), Synth { slant: 1 << 14, bold: 0 });
    assert!(synth_amount(marks::SLANT | marks::EMBOLDEN, 16.0).bold > 0);
    assert_eq!(synth_amount(marks::SMALL | marks::LATER_BIDI, 16.0), Synth { slant: 0, bold: 0 });
}
