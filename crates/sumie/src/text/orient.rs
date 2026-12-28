//! 縦書きの字の向き（`text-orientation`）。字ごとの向き（UAX #50 の Vertical_Orientation）は、おおまかな範囲で決める：漢字・かな・ハングル・
//! 全角の字は立て、ほかは寝かせる。

use super::shaped::marks;

/// 値の組の、字の向き（`TextStyle::orient`）。
pub(crate) const FLAT: u8 = 0;
pub(crate) const MIXED: u8 = 1;
pub(crate) const UPRIGHT: u8 = 2;
pub(crate) const SIDEWAYS: u8 = 3;

/// 縦書きの向き `orient` で、字 `c` を立てるか（[`marks`] のビット。寝かせるなら 0）。
pub(crate) fn upright_marks(c: char, orient: u8) -> u32 {
    match orient {
        UPRIGHT => marks::UPRIGHT,
        MIXED if turns_without_form(c) => marks::UPRIGHT | marks::NEEDS_FORM,
        MIXED if stands(c) => marks::UPRIGHT,
        _ => 0,
    }
}

/// 縦書きの字形があれば立て、なければ寝かせる字（括弧・長音・波線など）。
fn turns_without_form(c: char) -> bool {
    matches!(c, '\u{2329}' | '\u{232a}' | '\u{3008}'..='\u{3011}' | '\u{3014}'..='\u{301f}' | '\u{3030}' | '\u{30a0}' | '\u{30fc}'
        | '\u{fe59}'..='\u{fe5e}' | '\u{ff08}' | '\u{ff09}' | '\u{ff0d}' | '\u{ff1a}'..='\u{ff1e}' | '\u{ff3b}' | '\u{ff3d}' | '\u{ff3f}'
        | '\u{ff5b}'..='\u{ff60}' | '\u{ffe3}')
}

/// 立てる字。
fn stands(c: char) -> bool {
    matches!(c, '\u{a7}' | '\u{a9}' | '\u{ae}' | '\u{b1}' | '\u{bc}'..='\u{be}' | '\u{d7}' | '\u{f7}' | '\u{1100}'..='\u{11ff}'
        | '\u{203c}' | '\u{2042}' | '\u{2047}'..='\u{2049}' | '\u{2051}' | '\u{2100}'..='\u{218f}' | '\u{2460}'..='\u{24ff}'
        | '\u{25a0}'..='\u{27bf}' | '\u{2b00}'..='\u{2bff}' | '\u{2e80}'..='\u{a4cf}' | '\u{a960}'..='\u{a97f}'
        | '\u{ac00}'..='\u{d7ff}' | '\u{e000}'..='\u{faff}' | '\u{fe10}'..='\u{fe1f}' | '\u{fe30}'..='\u{fe48}'
        | '\u{fe50}'..='\u{fe57}' | '\u{ff01}'..='\u{ff60}' | '\u{ffe0}'..='\u{ffe7}' | '\u{1f000}'..='\u{1faff}'
        | '\u{20000}'..='\u{3fffd}')
}
