//! 組版の方式の選び方：区切りに当てる表（architecture.md §7.1）と、文字の種類で変わる決め（結合の記号の送り・`kern` 表を当てるか）。
//!
//! 置き換えは、`morx` があれば `morx`、なければ `GSUB`。位置は 2 段：
//!
//! 1. `kerx` があれば `kerx`（`GSUB` と `GPOS` の両方を当てる書体を除く）、なければ `GPOS`
//! 2. 1 で `kerx` を当てず、当てた `GPOS` に（この文字の種類と言語の）`kern` がないか `GPOS` を当てないなら、`kerx`、なければ `kern` 表
//!
//! 文字の種類の決めは、`hb-shape` 15.2.0 に手作りの書体を 178 の種類で組ませて読んだ（単位 O・K）。

use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::font::basic::Face;
use crate::font::sfnt::{Table, Tag};
use crate::text::aat;
use crate::text::buffer::Glyph;
use crate::text::ot::Layout;
use crate::text::ot::plan::Side;
use crate::unicode::Script;

/// 結合の記号に分類された字形の送りを、いつ 0 にするか。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MarkTime {
    /// しない
    Never,
    /// 位置を決める前（`GPOS` が足した送りは残る）
    Before,
    /// 位置を決めたあと（見えない字と同じ所）
    After,
}

/// 文字の種類の決め。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ScriptWays {
    pub(super) marks: MarkTime,
    /// 位置を決める表のない書体で、もとの字が結合の記号（Mn）なら、字形の分類によらず送りを 0 にする
    pub(super) by_char: bool,
    /// `kern` 表を当てる（`kerx` にはかからない）
    pub(super) kern: bool,
    /// `morx` で置き換える書体では、結合の記号の送りを残す
    pub(super) keeps_aat: bool,
}

/// ほとんどの文字の種類（ラテン・ギリシャ・キリル・漢字・かななど）。
const PLAIN: ScriptWays = ScriptWays { marks: MarkTime::After, by_char: true, kern: true, keeps_aat: false };
/// ヘブライ文字・アラビア文字・シリア文字（ターナとサマリアは [`PLAIN`]）。
const SEMITIC: ScriptWays = ScriptWays { keeps_aat: true, ..PLAIN };
const HANGUL: ScriptWays = ScriptWays { marks: MarkTime::Never, by_char: true, kern: true, keeps_aat: true };
const THAI: ScriptWays = ScriptWays { marks: MarkTime::After, by_char: false, kern: false, keeps_aat: true };
const KHMER: ScriptWays = ScriptWays { marks: MarkTime::Never, by_char: false, kern: false, keeps_aat: true };
/// ミャンマー・チベット・シンハラなど。
const CLUSTERED: ScriptWays = ScriptWays { marks: MarkTime::Before, by_char: false, kern: false, keeps_aat: true };

/// インド系の 9 種類（古い組み方の名前か、2 つ目の名前で組むとき、クメールと同じ）。
static INDIC: [Script; 9] =
    Script::all_named(&[*b"Beng", *b"Deva", *b"Gujr", *b"Guru", *b"Knda", *b"Mlym", *b"Orya", *b"Taml", *b"Telu"]);

/// [`CLUSTERED`] の種類。
#[rustfmt::skip]
static OTHERS: [Script; 92] = Script::all_named(&[
    *b"Adlm", *b"Ahom", *b"Bali", *b"Batk", *b"Berf", *b"Bhks", *b"Brah", *b"Bugi", *b"Buhd", *b"Cakm", *b"Cham", *b"Chrs", *b"Cpmn",
    *b"Diak", *b"Dogr", *b"Dupl", *b"Egyp", *b"Elym", *b"Gara", *b"Gong", *b"Gonm", *b"Gran", *b"Gukh", *b"Hano", *b"Hmng", *b"Hmnp",
    *b"Java", *b"Jurc", *b"Kali", *b"Kawi", *b"Khar", *b"Khoj", *b"Kits", *b"Krai", *b"Kthi", *b"Lana", *b"Lepc", *b"Limb", *b"Mahj",
    *b"Maka", *b"Mand", *b"Mani", *b"Marc", *b"Medf", *b"Modi", *b"Mong", *b"Mtei", *b"Mult", *b"Mymr", *b"Nagm", *b"Nand", *b"Newa",
    *b"Nkoo", *b"Onao", *b"Ougr", *b"Pcun", *b"Phag", *b"Phlp", *b"Plrd", *b"Rjng", *b"Rohg", *b"Saur", *b"Seal", *b"Shrd", *b"Sidd",
    *b"Sidt", *b"Sind", *b"Sinh", *b"Sogd", *b"Sogo", *b"Soyo", *b"Sund", *b"Sunu", *b"Sylo", *b"Tagb", *b"Takr", *b"Tale", *b"Tavt",
    *b"Tayo", *b"Tfng", *b"Tglg", *b"Tibt", *b"Tirh", *b"Tnsa", *b"Todr", *b"Tols", *b"Toto", *b"Tutg", *b"Vith", *b"Wcho", *b"Yezi",
    *b"Zanb",
]);

/// 文字の種類の決め。`chosen` は、書体の `GSUB` で選ばれた文字の種類の名前（`GSUB` がないか、どの名前も当たらなければ `None`）。手間は
/// 決まった量なので、呼び手が区切り 1 つの分に入れて払う。
pub(super) fn script_ways(script: Script, chosen: Option<Tag>) -> ScriptWays {
    match &script.tag() {
        b"Hang" => return HANGUL,
        b"Thai" | b"Laoo" => return THAI,
        b"Khmr" => return KHMER,
        b"Hebr" | b"Arab" => return SEMITIC,
        b"Syrc" if chosen != Some(Tag(*b"DFLT")) => return SEMITIC,
        _ => {}
    }
    let (indic, other) = (INDIC.contains(&script), OTHERS.contains(&script));
    match chosen.map(|t| t.0) {
        // 書体がその種類の組を持たない（ミャンマーの古い名前も）
        Some(tag) if &tag == b"DFLT" || &tag == b"latn" || (&tag == b"mymr" && other) => PLAIN,
        // インド系の 3 つ目の名前
        Some([.., b'3']) if indic => CLUSTERED,
        _ if indic => KHMER,
        _ if other => CLUSTERED,
        _ => PLAIN,
    }
}

/// 位置の 1 段目。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FirstWay {
    Kerx,
    Gpos,
    Nothing,
}

/// 書体 1 つの、組版の表（借りるだけ）。
#[derive(Clone, Copy)]
pub(super) struct FaceParts<'a> {
    pub(super) face: Face<'a>,
    pub(super) layout: Layout<'a>,
    pub(super) morx: Option<&'a [u8]>,
    pub(super) kerx: Option<&'a [u8]>,
    pub(super) ankr: Option<&'a [u8]>,
    /// Apple の形の `kern`（OpenType の形は `layout` が持つ）
    pub(super) apple_kern: Option<&'a [u8]>,
    /// `apple_kern` の副表の種類
    pub(super) apple_kinds: aat::kern::Kinds,
    pub(super) feat: Option<&'a [u8]>,
    pub(super) ltag: Option<&'a [u8]>,
    /// `trak`（`STAT` も持つ書体だけ）
    pub(super) trak: Option<&'a [u8]>,
    /// `GSUB` の文字の種類の一覧に `thai` がある
    pub(super) thai: bool,
    /// 可変の軸を持つ
    pub(super) varies: bool,
    /// `opsz` の軸を持つ
    pub(super) optical: bool,
}

impl<'a> FaceParts<'a> {
    /// 並びから取り除く字形か。`morx` のない書体では、[`aat::gone`] の見る `Glyph::lig` は合字の部分の番号なので、見ない。
    pub(super) fn removes(&self, g: &Glyph) -> bool {
        g.id == aat::DELETED || (self.morx.is_some() && aat::gone(g))
    }

    pub(super) fn new(
        budget: &Budget<'_>,
        face: Face<'a>,
        layout: Layout<'a>,
        thai: bool,
    ) -> Result<FaceParts<'a>, Error> {
        let apple_kern = face.table(Table::Kern).filter(|d| aat::kern::is_apple(d));
        let fvar = face.fvar();
        let mut optical = false;
        for k in 0..fvar.map_or(0, |f| f.axes()) {
            budget.spend(cost::VAR_AXIS)?;
            optical |= fvar.and_then(|f| f.axis(k)).is_some_and(|a| &a.tag.0 == b"opsz");
        }
        Ok(FaceParts {
            face,
            layout,
            morx: face.table(Table::Morx),
            kerx: face.table(Table::Kerx),
            ankr: face.table(Table::Ankr),
            apple_kern,
            apple_kinds: apple_kern.map_or(Ok(Default::default()), |d| aat::kern::kinds(d, budget))?,
            feat: face.table(Table::Feat),
            ltag: face.table(Table::Ltag),
            trak: face.table(Table::Trak).filter(|_| face.table(Table::Stat).is_some()),
            thai,
            varies: fvar.is_some(),
            optical,
        })
    }

    /// 1 段目が `first` のとき、結合の記号の位置を決めうる表を当てるか。
    pub(super) fn places_marks(&self, first: FirstWay, ways: ScriptWays) -> bool {
        first == FirstWay::Kerx
            || self.layout.places_marks(first == FirstWay::Gpos, ways.kern)
            || (ways.kern && self.apple_kinds.crosses)
    }

    /// 位置の 1 段目。`gpos` は、この文字の種類に `GPOS` を当てるか：`morx` のない書体のヘブライ文字には、`GPOS` に `hebr` の組がなければ（`DFLT` や
    /// `latn` の組があっても）当てない（`hb-shape` 15.2.0。ほかの文字の種類では、`DFLT` の組も当てる）。
    pub(super) fn first(&self, gpos: bool) -> FirstWay {
        let both = self.morx.is_none() && self.layout.has(Side::Gsub) && self.layout.has(Side::Gpos);
        if self.kerx.is_some() && !(both && gpos) {
            FirstWay::Kerx
        } else if gpos && self.layout.has(Side::Gpos) {
            FirstWay::Gpos
        } else {
            FirstWay::Nothing
        }
    }
}

#[cfg(test)]
mod tests;
