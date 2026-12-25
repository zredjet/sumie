//! 組む前の正規化：まとまりの字を、選んだ書体が持つ形に合わせて分け、並べ、合わせ、字形の番号にする。
//!
//! まとまりごとに（[`Normalizer::put_cluster`]）：
//!
//! 1. 記号の付かない字は、書体が持てばそのまま。持たなければ、持つ所まで 1 段ずつ正準に分解する。記号の付いた字とその記号は、書体が持つ
//!    限り深く分解する（記号の中に異体字セレクタがあれば、付かない字と同じ）
//! 2. 分けた字と結合の記号を並べ（下の「記号の順」）、書体が持つ合成済みの字に合わせる。合わせるのは、一度に組む続きの 2 字目から後ろに
//!    結合の記号があるときだけ（[`TextItem::joins`](super::item::TextItem::joins)。Chrome 159 の実測で、`hb-shape` はいつも合わせる）。それで
//!    足りない字があれば、まとまりの全部を合成した形（NFC）でも試す（書体の選びが、その形で持つ書体も「持つ」とみるため）
//! 3. OpenType の書体では、2 つの文字の種類だけ別の決まりがある（`hb-shape` 15.2.0 の実測。AAT の書体では、書体の `morx` に任せる）。
//!    ハングルの音節は、1 字にできなければ、途中の形を作らず字母のまま組む（[`Normalizer::hangul`]）。音節に付かない声点には、書体が持てば
//!    点線の丸を添え（[`Normalizer::lone_tone`]。文に書いてある丸の後ろでも。ここは Chrome 159 で、`hb-shape` は添えない）、文字の種類がハングルの区切りでは、2 の合成をしない（`=` ＋ U+0338 は 2 字のまま）。タイ文字の「ำ」（U+0E33）とラオ文字の
//!    U+0EB3 は、上の輪と「า」の 2 つに分け、輪を声調などの記号の前に置く（[`Normalizer::am`]）。タイ文字の記号は、`GSUB` に `thai` の
//!    ない古い書体では、私用領域に置かれた、ずらした形の字形に替える（[`Normalizer::old_thai`]）
//! 4. 異体字セレクタは、書体がその組を持てば、組の字形にして消す。続く記号と合わせた合成済みの字を書体が持てば、その字の、ふつうの字形になる
//! 5. 見えない字（Default_Ignorable）と制御文字は、幅 0 の印を付ける。書体の置き換えの規則（ZWJ など）が見るので、並びには残す
//! 6. 書体が持たない空白とハイフンは、[`super::space`] の代わりで描く印を付ける。U+2028・2029 は、続きの初めの区切り
//!    （[`TextItem::opens`](super::item::TextItem::opens)）なら書体の字形で、ほかは、書体が持っていても空白の代わりで描く（Chrome 159。手元で
//!    字形を持つのは Helvetica など 24 書体で、送りはどれも 0）
//! 7. それでもない字は .notdef。何が足りないかは書体の選びの答え（[`Missing`]）に従う：基の字がなければ、`cmap` を引き直さず全部を
//!    .notdef にする（絵の表を持つ書体は、描けないまとまりでも字形を引けてしまう）
//!
//! ## 記号の順
//!
//! 続く記号（クラスが 0 でない字）の並びごとに、[`mark_class`] の順に安定に並べる。正準の順との違いは、ヘブライ文字の点と母音・シャッダ・タイ文字の
//! 下の母音・テルグ文字の長さの記号・チベット文字の母音と U+0F39・0FC6・U+1A60 で、どの文字の種類の区切りでも、AAT の書体でも同じ。OpenType の書体では、そのあと [`MarkRule`] が、ヘブライ文字の区切りで隣り合う 2 つを
//! 入れ替え、アラビア文字の区切りで決まった記号（[`leads_marks`]）を前へ出す。[`MARK_RUN`] 個を超えて続く並びは、並べ替えない（書いた順のまま）。
//! どれも `hb-shape` 15.2.0 の出力から決めた（アラビア文字は UTR #53 と同じ）。並べ替えが U+034F をはさんで起きるはずだった所では、その U+034F に印
//! （[`norm_flags::HOLDS`]）を付ける。

use super::caps::CasedChar;
use super::space::stand_in;
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::font::basic::Face;
use crate::font::cmap::Variant;
use crate::font::fallback::{Missing, counts};
use crate::font::set::FontSet;
use crate::font::{FaceNo, GlyphId};
use crate::mem::{MVec, Plain};
use crate::unicode::cluster::Breaker;
use crate::unicode::norm::{MAX_DECOMPOSED, canonical_order, compose, decompose_step, nfc};
use crate::unicode::{Break, Category, Conjunct, Script, mirror, props};

/// [`NormChar::flags`] のビット。
pub(crate) mod norm_flags {
    /// 書体にない字（.notdef で描く。報告に載せる）
    pub(crate) const MISSING: u16 = 1 << 0;
    /// 見えない字・制御文字。字形の番号は、書体が持つものか .notdef。組む側は、OpenType の書体では、`GSUB` の規則が 1 度も当たらずに残った
    /// ものだけを、幅 0 にして描かない。当たったら（番号が替わらなくても、分かれた字形の全部も、合字も）印を落として、ふつうに描く：Noto Sans
    /// Mongolian の U+180E や、`fwid` で全角のハイフンになる U+00AD（Chrome 159 と `hb-shape` 15.2.0）。AAT の `morx` では、替わっても
    /// 幅 0 のまま（`hb-shape`）
    pub(crate) const HIDDEN: u16 = 1 << 1;
    /// ほかの字の字形を借りた空白かハイフン（幅は [`super::super::space::advance`]）
    pub(crate) const STAND_IN: u16 = 1 << 2;
    /// 前後の記号の並べ替えを止めている U+034F（前の記号のクラスが、後ろの記号より大きい）。書体の置き換えの規則が、これを見えない字として
    /// 飛ばさないための印（`text::shape` が読む）
    pub(crate) const HOLDS: u16 = 1 << 3;
}

/// 組む前の字 1 つ。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NormChar {
    /// 分けて合わせたあとの字（代わりの空白とハイフンは、元の字のまま）
    pub(crate) c: char,
    pub(crate) glyph: GlyphId,
    /// [`norm_flags`] のビット
    pub(crate) flags: u16,
    /// もとの字の番号（合わせた字は、その最初の字）。並べ替えた記号と、音節の前へ動いた声点では、前後する
    pub(crate) source: u32,
    /// 位置を一緒に受ける続きの、最初のもとの字の番号（[`Normalizer::put_cluster`]）
    pub(crate) cluster: u32,
}

impl Plain for NormChar {}

/// 途中の字。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct NormPart {
    c: char,
    source: u32,
    cluster: u32,
    glyph: GlyphId,
    /// 並べるクラス（[`mark_class`]。前へ出した記号は [`LED_BELOW`] か [`LED_ABOVE`]）
    class: u8,
    /// 異体字の組か、タイ文字の替えで、字形が決まっているか
    fixed: bool,
    /// ほかの字と合わせないか
    alone: bool,
    /// [`norm_flags::HOLDS`] の U+034F か
    holds: bool,
    pad: [u8; 2],
}

impl Plain for NormPart {}

impl NormPart {
    fn new(c: char, source: u32, cluster: u32) -> NormPart {
        let class = mark_class(c);
        NormPart { c, source, cluster, glyph: GlyphId(0), class, fixed: false, alone: false, holds: false, pad: [0; 2] }
    }
}

/// 結合の記号を並べるクラス（0 は並べ替えない字）。正準のクラスから、次の文字の記号だけ順を変える。分解しない記号 998 字の全部の組を `hb-shape` 15.2.0 に
/// 組ませ、入れ替わるかだけから求めた順で、どの文字の種類の区切りでも、`morx` の書体でも同じ：
///
/// - ヘブライ文字：シンの点（24・25）・ダゲシュ（21）・ラフェ（23）・ホラム（19）・母音・シュワー（10）・ヒリク（14）・クブツ（20）・メテグ（22）
/// - アラビア文字：シャッダ（33）が、母音（27〜32）の前
/// - タイ文字：下の母音（103）が、U+0E3A（9）の前
/// - テルグ文字：長さの印の U+0C55・0C56（84・91）が、いちばん前のほう（タイ文字の下の母音の次）
/// - チベット文字：U+0F39 が、U+0F71（129）の前。下の母音 U+0F74（132）が、上の母音（130）の前。U+0FC6 が、いちばん後ろ
/// - タイ・タム文字：U+1A60 が、いちばん後ろ
pub(crate) fn mark_class(c: char) -> u8 {
    match c {
        '\u{f39}' => return 128,
        '\u{fc6}' | '\u{1a60}' => return u8::MAX,
        _ => (),
    }
    match props(c).ccc() {
        24 => 10,
        25 => 11,
        21 => 12,
        23 => 13,
        19 => 14,
        11 => 15,
        12 => 16,
        13 => 17,
        15 => 18,
        16 => 19,
        17 => 20,
        18 => 21,
        10 => 22,
        14 => 23,
        20 => 24,
        22 => 25,
        33 => 27,
        ccc @ 27..=32 => ccc.saturating_add(1),
        103 => 3,
        84 => 4,
        91 => 5,
        132 => 130,
        130 => 131,
        ccc => ccc,
    }
}

/// 並べ替える記号の並びの、長さの上限（`hb-shape` 15.2.0。版に入る定数）。
pub(crate) const MARK_RUN: usize = 32;

/// 正準のクラスが 220 と 230 の、前へ出した記号のクラス（ほかの記号と比べるとき。`hb-shape` 15.2.0 の実測）。
const LED_BELOW: u8 = 25;
const LED_ABOVE: u8 = 26;

/// アラビア文字の区切りで前へ出す記号（UTR #53 の MCM。全部の記号を `hb-shape` 15.2.0 に組ませて、同じ 14 字だった）。
pub(crate) fn leads_marks(c: char) -> bool {
    matches!(c, '\u{654}' | '\u{655}' | '\u{658}' | '\u{6dc}' | '\u{6e3}' | '\u{6e7}' | '\u{6e8}')
        || matches!(c, '\u{8ca}' | '\u{8cb}' | '\u{8cd}'..='\u{8cf}' | '\u{8d3}' | '\u{8f3}')
}

/// 続く記号を [`mark_class`] の順に並べたあとの、文字の種類ごとの直し（OpenType の書体だけ）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MarkRule {
    /// 直さない
    Plain,
    /// ヘブライ文字の区切り：〔パタハかカマツ・シュワーかヒリク・メテグか下の記号〕と続けば、後ろの 2 つを入れ替える
    Hebrew,
    /// アラビア文字の区切り（シリア文字も）：クラス 220 と 230 の、それぞれの初めに続く [`leads_marks`] の記号を、並びの前へ出す（220 が先頭）
    Arabic,
}

impl MarkRule {
    /// 横書きの区切りの、文字の種類から。シリア文字の区切りを `GSUB` の `DFLT` の組で組む書体（`plain_script`）では、前へ出さない。`hb-shape` は、
    /// アラビア文字を縦の向きで組むときも前へ出さない（縦書きの単位が見る）。ヘブライ文字の入れ替えは、縦の向きでも同じ。
    pub(crate) fn of(script: Script, plain_script: bool) -> MarkRule {
        match &script.tag() {
            b"Hebr" => MarkRule::Hebrew,
            b"Arab" => MarkRule::Arabic,
            b"Syrc" if !plain_script => MarkRule::Arabic,
            _ => MarkRule::Plain,
        }
    }

    /// 並べた記号の並び 1 つを直す。長さは [`MARK_RUN`] までなので、手間はまとめて払う。
    fn mend(self, budget: &Budget<'_>, run: &mut [NormPart]) -> Result<(), Error> {
        match self {
            MarkRule::Plain => Ok(()),
            MarkRule::Hebrew => {
                budget.spend(run.len() as u64)?;
                for k in 2..run.len() {
                    if let Some([a, b, c]) = k.checked_sub(2).and_then(|from| run.get_mut(from..=k))
                        && matches!(a.class, 20 | 21)
                        && matches!(b.class, 22 | 23)
                        && matches!(c.class, 25 | 220)
                    {
                        core::mem::swap(b, c);
                        break;
                    }
                }
                Ok(())
            }
            MarkRule::Arabic => {
                let below = lead_marks(budget, run, 220, LED_BELOW)?;
                lead_marks(budget, run.get_mut(below..).unwrap_or(&mut []), 230, LED_ABOVE)?;
                Ok(())
            }
        }
    }
}

/// クラス `class` の記号の初めに続く [`leads_marks`] の記号を、`run` の前へ順のまま出して、クラスを `led` にする。出した数を返す。
fn lead_marks(budget: &Budget<'_>, run: &mut [NormPart], class: u8, led: u8) -> Result<usize, Error> {
    budget.spend(run.len() as u64)?;
    let Some(from) = run.iter().position(|p| p.class == class) else { return Ok(0) };
    let marks = run.get(from..).unwrap_or(&[]).iter();
    let count = marks.take_while(|p| p.class == class && leads_marks(p.c)).count();
    for to in 0..count {
        // 1 つずつ、隣と入れ替えて `from` 個だけ前へ
        budget.spend(from as u64)?;
        for at in (to..from.saturating_add(to)).rev() {
            if let Some([a, b]) = run.get_mut(at..=at.saturating_add(1)) {
                core::mem::swap(a, b);
            }
        }
        if let Some(p) = run.get_mut(to) {
            p.class = led;
        }
    }
    Ok(count)
}

/// ヘブライ文字の、正準の合成にない合成済みの字（合成の除外の字と、点の付いたシンにダゲシュを足した 2 組。全部の字と記号の組を `hb-shape` 15.2.0
/// に組ませた答え）。
pub(crate) fn hebrew_form(a: char, b: char) -> Option<char> {
    Some(match (a, b) {
        ('\u{5d9}', '\u{5b4}') => '\u{fb1d}',
        ('\u{5f2}', '\u{5b7}') => '\u{fb1f}',
        ('\u{5e9}', '\u{5c1}') => '\u{fb2a}',
        ('\u{5e9}', '\u{5c2}') => '\u{fb2b}',
        ('\u{fb49}', '\u{5c1}') | ('\u{fb2a}', '\u{5bc}') => '\u{fb2c}',
        ('\u{fb49}', '\u{5c2}') | ('\u{fb2b}', '\u{5bc}') => '\u{fb2d}',
        ('\u{5d0}', '\u{5b7}') => '\u{fb2e}',
        ('\u{5d0}', '\u{5b8}') => '\u{fb2f}',
        ('\u{5d5}', '\u{5b9}') => '\u{fb4b}',
        ('\u{5d1}', '\u{5bf}') => '\u{fb4c}',
        ('\u{5db}', '\u{5bf}') => '\u{fb4d}',
        ('\u{5e4}', '\u{5bf}') => '\u{fb4e}',
        // ダゲシュの付いた字は、字の順に並ぶ（ヘト・語末の字・アインの所は空き）
        ('\u{5d0}'..='\u{5ea}', '\u{5bc}')
            if !matches!(a, '\u{5d7}' | '\u{5dd}' | '\u{5df}' | '\u{5e2}' | '\u{5e5}') =>
        {
            return char::from_u32(u32::from(a).saturating_add(0xfb30 - 0x5d0));
        }
        _ => return None,
    })
}

/// 書体が持つかを見る字か（書体の選びと同じ）。
fn is_seen(c: char) -> bool {
    counts(c, props(c))
}

/// ハングルの声点（傍点）と、付く音節がないときの点線の丸。
fn is_tone(c: char) -> bool {
    matches!(c, '\u{302e}' | '\u{302f}')
}

const CIRCLE: char = '\u{25cc}';

/// 行と段落の区切りの字（決まり 6）。
fn is_line(c: char) -> bool {
    matches!(c, '\u{2028}' | '\u{2029}')
}

/// 異体字セレクタ（`cmap` の組を引くもの。モンゴル文字のものは置き換えの規則が見るので、入れない）。
fn is_selector(c: char) -> bool {
    matches!(c, '\u{fe00}'..='\u{fe0f}' | '\u{e0100}'..='\u{e01ef}')
}

/// ハングルの音節の字か字母か。
fn is_hangul(c: char) -> bool {
    matches!(props(c).grapheme_break(), Break::L | Break::V | Break::T | Break::Lv | Break::Lvt)
}

/// 前の字の番号を続ける字か（結合の記号・ZWJ など、ふつうの字の後ろでまとまりが切れない字）。UAX #29 が切るミャンマー文字の U+102C・1038 なども、
/// 結合の記号（Mc）なら続ける。
fn follows(c: char) -> bool {
    let mut breaker = Breaker::new();
    breaker.next(props('a'));
    c != NON_JOINER && (props(c).category().is_mark() || !breaker.next(props(c)))
}

/// UAX #29（GB9c）が前の子音とつなぐ子音か（AAT の書体では、自分の番号で始まる）。
fn is_consonant(c: char) -> bool {
    props(c).conjunct() == Conjunct::Consonant
}

/// 前置きの字（GB9b）`before` の次の字 `c` が、自分の番号で始まるか。書体はひとまとまりで選ぶが、位置は別々に受ける（U+0601 の後ろの字など。
/// `hb-shape` 15.2.0 と、`y` の並び・`textLength` での Chrome 159）。書式の字（Cf）でない前置きの字は、インド系の音節の頭の字なので、AAT の書体だけ。
fn leaves_prefix(before: Option<&CasedChar>, c: char, aat: bool) -> bool {
    before.is_some_and(|b| {
        let own = props(b.c);
        own.grapheme_break() == Break::Prepend && (aat || own.category() == Category::Cf) && !follows(c)
    })
}

/// タイ文字の「ำ」とラオ文字の U+0EB3 の、分けた 2 字（上の輪と「า」）。
pub(super) fn am_parts(c: char) -> Option<(char, char)> {
    match c {
        '\u{e33}' => Some(('\u{e4d}', '\u{e32}')),
        '\u{eb3}' => Some(('\u{ecd}', '\u{eb2}')),
        _ => None,
    }
}

/// U+200C。
pub(super) const NON_JOINER: char = '\u{200c}';
/// U+034F（クラスが 0 の、見えない記号。並べ替えを止める）。
const GRAPHEME_JOINER: char = '\u{34f}';

/// タイ文字とラオ文字の、上に付く母音・声調・輪（[`Normalizer::am`] の輪が前に出るもの。`hb-shape` 15.2.0 の実測）。
fn is_above(c: char) -> bool {
    matches!(c, '\u{e31}' | '\u{e34}'..='\u{e37}' | '\u{e47}'..='\u{e4e}')
        || matches!(c, '\u{eb1}' | '\u{eb4}'..='\u{eb7}' | '\u{ebb}' | '\u{ec8}'..='\u{ece}')
}

/// 区切りの組み方のうち、正規化が見るもの（組む側が、書体と区切りごとに決める）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Ways {
    /// AAT の組版（`morx`）で組む
    pub(crate) aat: bool,
    /// 書体の `GSUB` の ScriptList に、タイ文字（`thai`）の記録がある
    pub(crate) thai: bool,
    /// 区切りの向きが右から左（鏡の字に替える。[`Normalizer::mirrored`]）
    pub(crate) rtl: bool,
    /// 書体の `GSUB` に区切りの文字の種類の組がなく、`DFLT` の組で組む（[`MarkRule::of`]）
    pub(crate) plain_script: bool,
    /// 書体の `GPOS` の `mark` を、この区切りに当てる（[`ItemWays::hebrew_forms`]）
    pub(crate) attaches: bool,
}

impl Ways {
    /// 左から右の、`mark` を当てる OpenType の書体。
    pub(crate) const PLAIN: Ways = Ways { aat: false, thai: true, rtl: false, plain_script: false, attaches: true };
}

/// 区切りが決めるもの（[`Normalizer::use_item`]）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ItemWays {
    /// 文字の種類がハングル
    pub(crate) hangul: bool,
    /// 文字の種類がタイ文字
    pub(crate) thai: bool,
    /// 続きの初めの区切り（U+2028・2029 を、書体の字形で描く）
    pub(crate) opens: bool,
    /// 分けた字を合わせ直す（[`TextItem::joins`](super::item::TextItem::joins)）
    pub(crate) joins: bool,
    /// 記号の順の直し
    pub(crate) marks: MarkRule,
    /// 合わせ直すときに、[`hebrew_form`] の字も使う：文字の種類がヘブライ文字で、書体の `GPOS` の `mark` をこの区切りに当てない（`GPOS` に `hebr` の組が
    /// ない〔`DFLT` や `latn` の組に `mark` があっても〕・`mark` が `GPOS` のその組にも `GSUB` にもない・`font-feature-settings` で切った）とき。AAT の書体では使わない
    pub(crate) hebrew_forms: bool,
}

/// 古いタイ文字の書体の、ずらした形。
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ThaiForm {
    /// 背の高い子音の上で、左へ
    Left,
    /// 背の高い子音の、上の記号のさらに上で、左へ
    LeftHigh,
    /// ふつうの子音のすぐ上で、下へ
    Low,
    /// 下に伸びた子音か、下の記号のさらに下で、下へ
    Down,
    /// 下を切った子音
    Cut,
}

impl ThaiForm {
    pub(crate) const ALL: [ThaiForm; 5] =
        [ThaiForm::Left, ThaiForm::LeftHigh, ThaiForm::Low, ThaiForm::Down, ThaiForm::Cut];
}

/// 元の字と形から、その字形を置く私用領域の字（Windows の書体のもの、Mac の書体のものの順。`hb-shape` 15.2.0 と Chrome 159 の実測）。
pub(crate) fn thai_form(c: char, form: ThaiForm) -> Option<[char; 2]> {
    use ThaiForm::{Cut, Down, Left, LeftHigh, Low};
    Some(match (form, c) {
        (Left, '\u{e31}') => ['\u{f710}', '\u{f884}'],
        (Left, '\u{e34}') => ['\u{f701}', '\u{f885}'],
        (Left, '\u{e35}') => ['\u{f702}', '\u{f886}'],
        (Left, '\u{e36}') => ['\u{f703}', '\u{f887}'],
        (Left, '\u{e37}') => ['\u{f704}', '\u{f888}'],
        (Left, '\u{e47}') => ['\u{f712}', '\u{f889}'],
        (Left, '\u{e4d}') => ['\u{f711}', '\u{f899}'],
        (Left, '\u{e48}') => ['\u{f705}', '\u{f88c}'],
        (Left, '\u{e49}') => ['\u{f706}', '\u{f88f}'],
        (Left, '\u{e4a}') => ['\u{f707}', '\u{f892}'],
        (Left, '\u{e4b}') => ['\u{f708}', '\u{f895}'],
        (Left, '\u{e4c}') => ['\u{f709}', '\u{f898}'],
        (LeftHigh, '\u{e48}') => ['\u{f713}', '\u{f88a}'],
        (LeftHigh, '\u{e49}') => ['\u{f714}', '\u{f88d}'],
        (LeftHigh, '\u{e4a}') => ['\u{f715}', '\u{f890}'],
        (LeftHigh, '\u{e4b}') => ['\u{f716}', '\u{f893}'],
        (LeftHigh, '\u{e4c}') => ['\u{f717}', '\u{f896}'],
        (Low, '\u{e48}') => ['\u{f70a}', '\u{f88b}'],
        (Low, '\u{e49}') => ['\u{f70b}', '\u{f88e}'],
        (Low, '\u{e4a}') => ['\u{f70c}', '\u{f891}'],
        (Low, '\u{e4b}') => ['\u{f70d}', '\u{f894}'],
        (Low, '\u{e4c}') => ['\u{f70e}', '\u{f897}'],
        (Down, '\u{e38}') => ['\u{f718}', '\u{f89b}'],
        (Down, '\u{e39}') => ['\u{f719}', '\u{f89c}'],
        (Down, '\u{e3a}') => ['\u{f71a}', '\u{f89d}'],
        (Cut, '\u{e0d}') => ['\u{f70f}', '\u{f89a}'],
        (Cut, '\u{e10}') => ['\u{f700}', '\u{f89e}'],
        _ => return None,
    })
}

/// 1 つの書体の正規化。作業の並びを使い回す。
pub(crate) struct Normalizer<'a, 'b> {
    budget: &'b Budget<'b>,
    set: &'a FontSet,
    no: FaceNo,
    face: Option<Face<'a>>,
    ways: Ways,
    item: ItemWays,
    /// すぐ前が、声点を付けられる音節
    toned: bool,
    /// 足している字の [`NormChar::cluster`]
    cluster: u32,
    parts: MVec<'b, NormPart>,
    /// 鏡の字に替えたまとまりの置き場
    turned: MVec<'b, CasedChar>,
}

impl<'a, 'b> Normalizer<'a, 'b> {
    pub(crate) fn new(budget: &'b Budget<'b>, set: &'a FontSet) -> Normalizer<'a, 'b> {
        let item = ItemWays {
            hangul: false,
            thai: false,
            opens: true,
            joins: true,
            marks: MarkRule::Plain,
            hebrew_forms: false,
        };
        Normalizer {
            budget,
            set,
            no: FaceNo(0),
            face: None,
            ways: Ways::PLAIN,
            item,
            toned: false,
            cluster: 0,
            parts: MVec::new(budget),
            turned: MVec::new(budget),
        }
    }

    /// 区切りを替える：書体と、その組み方と、区切りが決めるもの。
    pub(crate) fn use_item(&mut self, no: FaceNo, ways: Ways, item: ItemWays) {
        (self.ways, self.item) = (ways, item);
        if self.face.is_none() || no != self.no {
            (self.no, self.face) = (no, self.set.face(no));
        }
    }

    /// 書体が持つ字の字形（絵だけの字は、持つとみない）。
    fn held(&self, c: char) -> Result<Option<GlyphId>, Error> {
        match self.face {
            Some(face) if self.set.has(self.budget, self.no, c)? => face.glyph(self.budget, c),
            _ => Ok(None),
        }
    }

    /// 右から左の区切りで、字 `c` の代わりに組む鏡の字（`(` なら `)`）。書体が鏡の字を持たなければ `None`（`c` のまま組み、`rtlm` を当てる。
    /// `hb-shape` 15.2.0）。
    pub(crate) fn mirrored(&self, c: char) -> Result<Option<char>, Error> {
        self.budget.spend(cost::UNICODE_MIRROR)?;
        match mirror(c) {
            Some(m) if self.held(m)?.is_some() => Ok(Some(m)),
            _ => Ok(None),
        }
    }

    /// まとまり 1 つ（もとの字の番号の順。空なら何もしない）を、`out` の後ろに足す。`missing` は、書体の選びの答え。`before` は、同じ区切りで
    /// 前のまとまりが足した最後の字の [`NormChar::cluster`]。
    ///
    /// [`NormChar::cluster`] は、位置を一緒に受ける続き（`textLength` の配りと字の間の単位）の番号で、UAX #29 のまとまりとは次の所だけ違う
    /// （`hb-shape` 15.2.0 と、Chrome 159 の `textLength` の配りの実測）：
    ///
    /// - U+200C と、大文字に写した下付きのイオタは、自分の番号で始まる（後ろの記号は、その番号を続ける。区切りの側が、初めから別のまとまりにする）
    /// - ハングルは、音節（字母の並びか、音節の字と終声）ごとに始まる。AAT の書体では、合わさらない字母ごとに始まる
    /// - 分けなかった「ำ」（U+0E33・U+0EB3。AAT の書体と、「า」か輪を持たない書体）は、自分の番号で始まる
    /// - 結んだ子音（GB9c がつなぐ「क्ष」など）は、AAT の書体では子音ごとに始まる。OpenType の書体では、1 つの字形になるとみて分けない（結びの
    ///   字形を持たない書体では、Chrome と `hb-shape` は子音ごと。組んだ結びを見て決めるのは、並べ替えの組み方〔M6〕と一緒に）
    /// - U+200B のような、まとまりが必ず切れる字の後ろの結合の記号は、前の番号を続ける。ミャンマー文字の U+102C・1038 のような、まとまりの頭に
    ///   なる記号（Mc）も同じ
    ///
    /// `letter-spacing` だけは、番号の最初の字が BMP の Default_Ignorable か U+FFFC なら足さず、つながる文字の区切り
    /// （[`marks::CURSIVE`](super::shaped::marks::CURSIVE)）では、語の間も入る空白の番号にだけ足す（L が見る）。
    ///
    /// 右から左の区切りでは、分ける前に、字ごとに鏡の字に替える（[`Normalizer::mirrored`]）：`<` ＋ U+0338 は `≯` になる。
    pub(crate) fn put_cluster(
        &mut self,
        chars: &[CasedChar],
        missing: Missing,
        before: Option<u32>,
        out: &mut MVec<'_, NormChar>,
    ) -> Result<(), Error> {
        if !self.ways.rtl {
            return self.put_letters(chars, missing, before, out);
        }
        let mut turned = core::mem::replace(&mut self.turned, MVec::new(self.budget));
        turned.clear();
        for t in chars {
            turned.push(CasedChar { c: self.mirrored(t.c)?.unwrap_or(t.c), ..*t })?;
        }
        self.put_letters(turned.as_slice(), missing, before, out)?;
        self.turned = turned;
        Ok(())
    }

    /// [`Normalizer::put_cluster`] の、鏡の字に替えたあと。
    fn put_letters(
        &mut self,
        chars: &[CasedChar],
        missing: Missing,
        before: Option<u32>,
        out: &mut MVec<'_, NormChar>,
    ) -> Result<(), Error> {
        let mut before = before.filter(|_| chars.first().is_some_and(|first| follows(first.c)));
        let mut rest = chars;
        while let Some(first) = rest.first() {
            let mut n = 1usize;
            while rest.get(n).is_some_and(|t| t.c != NON_JOINER) {
                self.budget.spend(cost::OP_STEP)?;
                n = n.saturating_add(1);
            }
            self.cluster = before.take().unwrap_or(first.source);
            self.put_part_of_cluster(rest.get(..n).unwrap_or(&[]), missing, out)?;
            rest = rest.get(n..).unwrap_or(&[]);
        }
        Ok(())
    }

    /// 後ろの書体で描く、隣のまとまりの字 `chars` を、この書体で組む前の字にして足し、足した字の数を返す（組んだあとで捨てる字。
    /// [`TextItem::beside`](super::item::TextItem::beside)）。U+3000 は空白の字形を借りる。この書体が持たない字は「ない字」の字形で足す：Chrome 159 は、その形で続きの全部を組んでから足りないまとまりを
    /// 描き直すので、「ない字」との組で変わった字形と送りが残る（Apple Chancery の `"日本"` の、閉じる方の引用符）。
    pub(crate) fn put_neighbor(&mut self, chars: &[CasedChar], out: &mut MVec<'_, NormChar>) -> Result<u32, Error> {
        let base = out.len();
        self.put_cluster(chars, Missing::Marks, None, out)?;
        for n in out.as_mut_slice().get_mut(base..).unwrap_or(&mut []) {
            self.budget.spend(cost::OP_STEP)?;
            if n.c == '\u{3000}'
                && n.flags & norm_flags::MISSING != 0
                && let Some(space) = self.held(' ')?
            {
                (n.glyph, n.flags) = (space, norm_flags::STAND_IN);
            }
        }
        u32::try_from(out.len().saturating_sub(base)).map_err(|_| self.budget.too_large())
    }

    /// U+200C の前で切った続き 1 つ（U+200C をまたいで並べ替わる・合わさる字はない）。
    fn put_part_of_cluster(
        &mut self,
        chars: &[CasedChar],
        missing: Missing,
        out: &mut MVec<'_, NormChar>,
    ) -> Result<(), Error> {
        if missing == Missing::Base {
            let mut before = None;
            for t in chars {
                self.budget.spend(cost::NORM_CHAR)?;
                // 字母の並びは、OpenType の書体なら 1 つの音節
                let joined = !self.ways.aat && matches!(props(t.c).grapheme_break(), Break::V | Break::T);
                if (is_hangul(t.c) && !joined)
                    || am_parts(t.c).is_some()
                    || (self.ways.aat && is_consonant(t.c))
                    || leaves_prefix(before, t.c, self.ways.aat)
                {
                    self.cluster = t.source;
                }
                before = Some(t);
                let flags = if is_seen(t.c) { norm_flags::MISSING } else { norm_flags::HIDDEN };
                out.push(NormChar { c: t.c, glyph: GlyphId(0), flags, source: t.source, cluster: self.cluster })?;
            }
            return Ok(());
        }
        self.parts.clear();
        // ハングルの区切りでは合わせ直さないので、持つ所まで浅く分ける
        let joins = self.ways.aat || !self.item.hangul;
        let mut deep = true;
        let mut from = 0usize;
        while let [t, rest @ ..] = chars.get(from..).unwrap_or(&[]) {
            self.budget.spend(cost::NORM_CHAR)?;
            let toned = core::mem::replace(&mut self.toned, false);
            // 裏返した並びの、頭の記号だった字（[`TextItems`](super::item::TextItems) の `put_turned`）
            self.cluster = self.cluster.min(t.source);
            if from == 0 || !props(t.c).category().is_mark() {
                // 前のまとまりの番号を続ける記号は、前の字に付いた記号と同じに分ける
                let joined = from == 0 && self.cluster != t.source && props(t.c).category().is_mark();
                deep = if joined { self.marked(chars)? } else { !is_selector(t.c) && self.marked(rest)? };
            }
            let before = from.checked_sub(1).and_then(|k| chars.get(k));
            if is_hangul(t.c) || (self.ways.aat && is_consonant(t.c)) || leaves_prefix(before, t.c, self.ways.aat) {
                self.cluster = t.source;
            }
            let used = if self.ways.aat { 0 } else { self.hangul(*t, rest)? };
            if used > 0 {
                from = from.saturating_add(used);
                continue;
            }
            from = from.saturating_add(1);
            if !joins && !toned && is_tone(t.c) && self.lone_tone(*t)? {
                continue;
            }
            if let Some(s) = rest.first().filter(|s| is_selector(s.c))
                && let Some(glyph) = self.sequence(t.c, s.c)?
            {
                let part = NormPart::new(t.c, t.source, self.cluster);
                self.parts.push(NormPart { glyph, fixed: true, ..part })?;
                from = from.saturating_add(1);
                continue;
            }
            if self.ways.aat || !self.am(*t)? {
                if am_parts(t.c).is_some() {
                    self.cluster = t.source;
                }
                self.split(*t, deep && joins)?;
            }
        }
        self.toned = false;
        if self.item.thai && !self.ways.aat && !self.ways.thai {
            self.old_thai()?;
        }
        self.order_marks()?;
        if joins && self.item.joins {
            self.recompose()?;
        }
        if missing == Missing::Nothing && !self.complete()? {
            self.whole(chars)?;
        }
        self.put_all(out)
    }

    /// `parts` の記号を並べ（モジュールの「記号の順」）、並べ替えを止めている U+034F に印を付ける。
    fn order_marks(&mut self) -> Result<(), Error> {
        let budget = self.budget;
        let rule = if self.ways.aat { MarkRule::Plain } else { self.item.marks };
        let parts = self.parts.as_mut_slice();
        let (mut from, mut grapheme_joiner) = (0usize, false);
        while let Some(first) = parts.get(from) {
            budget.spend(cost::NORM_CHAR)?;
            grapheme_joiner |= first.c == GRAPHEME_JOINER;
            let mut to = from.saturating_add(1);
            if first.class != 0 {
                while parts.get(to).is_some_and(|p| p.class != 0) {
                    budget.spend(cost::NORM_CHAR)?;
                    to = to.saturating_add(1);
                }
                let run = parts.get_mut(from..to).unwrap_or(&mut []);
                if run.len() <= MARK_RUN {
                    canonical_order(budget, run, |p| p.class)?;
                    rule.mend(budget, run)?;
                }
            }
            from = to;
        }
        if grapheme_joiner {
            for at in 1..parts.len() {
                budget.spend(cost::OP_STEP)?;
                if let Some([a, joiner, b]) = at.checked_sub(1).and_then(|k| parts.get_mut(k..=at.saturating_add(1)))
                    && joiner.c == GRAPHEME_JOINER
                {
                    joiner.holds = b.class != 0 && a.class > b.class;
                }
            }
        }
        Ok(())
    }

    /// `rest` の頭に記号が付いていて、その中に異体字セレクタがないか。
    fn marked(&self, rest: &[CasedChar]) -> Result<bool, Error> {
        let mut any = false;
        for n in rest {
            self.budget.spend(cost::NORM_CHAR)?;
            if is_selector(n.c) {
                return Ok(false);
            }
            if !props(n.c).category().is_mark() {
                break;
            }
            any = true;
        }
        Ok(any)
    }

    /// ハングルの音節 1 つ（字母の並び・音節の字・音節の字と終声）を足し、使った字の数を返す（音節でなければ 0）。
    ///
    /// 書体が音節の全部を 1 字で持てば、それにする。でなければ、字母の並びは字母のまま（初声と中声だけを合わせることはしない）。音節の字は、
    /// 字母の全部（終声が続くなら、初声と中声）を書体が持てば字母に分け、持たなければそのまま。
    fn hangul(&mut self, t: CasedChar, rest: &[CasedChar]) -> Result<usize, Error> {
        let second = rest.first().map(|n| n.c);
        let tail = |c: Option<char>| c.filter(|c| matches!(c, '\u{11a8}'..='\u{11ff}' | '\u{d7cb}'..='\u{d7fb}'));
        // 初声と中声、終声と、使った字の数
        let (two, last, used): (_, _, usize) = match (t.c, second) {
            ('\u{1100}'..='\u{1112}', Some(v @ '\u{1161}'..='\u{1175}')) => {
                let last = tail(rest.get(1).map(|n| n.c));
                (Some((t.c, v)), last, if last.is_some() { 3 } else { 2 })
            }
            ('\u{ac00}'..='\u{d7a3}', _) => {
                let Some((a, Some(b))) = decompose_step(t.c) else { return Ok(0) };
                if tail(Some(b)).is_some() {
                    (decompose_step(a).and_then(|(l, v)| Some((l, v?))), Some(b), 1)
                } else {
                    let last = tail(second);
                    (Some((a, b)), last, if last.is_some() { 2 } else { 1 })
                }
            }
            _ => return self.old_hangul(t, rest),
        };
        let Some((l, v)) = two else { return Ok(0) };
        self.budget.spend(cost::NORM_CHAR.saturating_add(cost::UNICODE_COMPOSE))?;
        let open = compose(l, v);
        let whole = match open.and_then(|c| last.map_or(Some(c), |last| compose(c, last))) {
            Some(c) if self.held(c)?.is_some() => Some(c),
            _ => None,
        };
        // 音節の字なら、中声は同じ字から。終声は、同じ字からか、続きの字
        let syllable = matches!(t.c, '\u{ac00}'..='\u{d7a3}');
        let own = last.filter(|_| used == 1);
        let mut split = !syllable || (self.held(l)?.is_some() && self.held(v)?.is_some());
        if let Some(last) = own {
            split = split && self.held(last)?.is_some();
        }
        if whole.is_none()
            && !split
            && let (Some(open), Some(last)) = (open, own)
            && self.held(open)?.is_some()
            && self.held(last)?.is_some()
        {
            // 終声つきの音節の字は、「終声のない音節」と終声に分けてもよい（このときだけ、声点は動かない）
            self.jamo(open, t.source)?;
            self.jamo(last, t.source)?;
            return Ok(used);
        }
        // 音節の字と終声の 2 字は、1 字にできなければ、書体が音節の字も字母も持つときだけ、声点の前の 1 音節とみる
        let apart = syllable && used == 2 && whole.is_none() && !(split && self.held(t.c)?.is_some());
        self.toned = !apart;
        if !apart {
            self.lower_cluster(rest, used);
        }
        let taken = used.saturating_add(if apart { 0 } else { self.tone(rest, used)? });
        if let Some(c) = whole {
            self.jamo(c, t.source)?;
            return Ok(taken);
        }
        let source = |k: usize| rest.get(k).map_or(t.source, |n| n.source);
        let (second, third) = match (syllable, own) {
            (true, Some(_)) => (t.source, t.source),
            (true, None) => (t.source, source(0)),
            (false, _) => (source(0), source(1)),
        };
        if split {
            self.jamo(l, t.source)?;
            self.jamo(v, second)?;
        } else {
            self.jamo(t.c, t.source)?;
        }
        if let Some(last) = last.filter(|_| split || own.is_none()) {
            if apart {
                self.cluster = third;
            }
            self.jamo(last, third)?;
        }
        Ok(taken)
    }

    /// 初声か中声が今の音節にない（古い字母・埋め草）音節 1 つ（初声・中声と、あれば終声）。字母のまま組む。
    fn old_hangul(&mut self, t: CasedChar, rest: &[CasedChar]) -> Result<usize, Error> {
        let leads = matches!(t.c, '\u{1100}'..='\u{115f}' | '\u{a960}'..='\u{a97c}');
        let Some(v) =
            rest.first().filter(|n| leads && matches!(n.c, '\u{1160}'..='\u{11a7}' | '\u{d7b0}'..='\u{d7c6}'))
        else {
            return Ok(0);
        };
        let last = rest.get(1).filter(|n| matches!(n.c, '\u{11a8}'..='\u{11ff}' | '\u{d7cb}'..='\u{d7fb}'));
        self.budget.spend(cost::NORM_CHAR)?;
        let used: usize = if last.is_some() { 3 } else { 2 };
        self.toned = true;
        self.lower_cluster(rest, used);
        let taken = used.saturating_add(self.tone(rest, used)?);
        self.jamo(t.c, t.source)?;
        self.jamo(v.c, v.source)?;
        if let Some(last) = last {
            self.jamo(last.c, last.source)?;
        }
        Ok(taken)
    }

    /// 音節の番号を、音節の `used` 字（`rest` は 2 字目から）のいちばん小さい番号にする（裏返した並びでは、後ろの字のほうが小さい）。
    fn lower_cluster(&mut self, rest: &[CasedChar], used: usize) {
        // 手間：決まった数（多くて 2 字。呼び手が音節ごとに払う）
        for n in rest.iter().take(used.saturating_sub(1)) {
            self.cluster = self.cluster.min(n.source);
        }
    }

    /// `used` 字の音節のすぐ後ろの声点は、送りがあれば（書体にない字の .notdef も）、音節の前に置く。使った字の数を返す。
    fn tone(&mut self, rest: &[CasedChar], used: usize) -> Result<usize, Error> {
        let tone = used.checked_sub(1).and_then(|k| rest.get(k)).filter(|n| is_tone(n.c));
        if let Some(tone) = tone
            && self.is_wide(tone.c)?
        {
            self.jamo(tone.c, tone.source)?;
            self.toned = false;
            return Ok(1);
        }
        Ok(0)
    }

    /// 音節のすぐ後ろでない声点：書体が点線の丸（U+25CC）を持てば、丸を添えて足す（声点に送りがあれば〔声点・丸〕、なければ〔丸・声点〕の順）。
    /// 持たなければ何もしない（`false`）。
    fn lone_tone(&mut self, t: CasedChar) -> Result<bool, Error> {
        if self.held(CIRCLE)?.is_none() {
            return Ok(false);
        }
        let two = if self.is_wide(t.c)? { [t.c, CIRCLE] } else { [CIRCLE, t.c] };
        for c in two {
            self.jamo(c, t.source)?;
        }
        Ok(true)
    }

    /// 字の字形（なければ .notdef）に、送りがあるか。
    fn is_wide(&self, c: char) -> Result<bool, Error> {
        let Some(face) = self.face else { return Ok(false) };
        Ok(face.advance(self.held(c)?.unwrap_or(GlyphId(0))).is_some_and(|w| w != 0))
    }

    /// タイ文字の「ำ」とラオ文字の U+0EB3 を、上の輪と「า」の 2 つに分ける。輪は、すぐ前に続く上の記号（母音・声調）の前に置く。書体が
    /// 2 つを持たなければ分けない（`false`）。
    fn am(&mut self, t: CasedChar) -> Result<bool, Error> {
        let Some((ring, aa)) = am_parts(t.c) else { return Ok(false) };
        if self.held(ring)?.is_none() || self.held(aa)?.is_none() {
            return Ok(false);
        }
        let mut at = self.parts.len();
        while let Some(before) = at.checked_sub(1)
            && self.parts.get(before).is_some_and(|p| is_above(p.c))
        {
            self.budget.spend(cost::NORM_CHAR)?;
            at = before;
        }
        self.parts.insert(at, NormPart::new(ring, t.source, self.cluster))?;
        self.put_part(aa, t.source)?;
        Ok(true)
    }

    /// 古いタイ文字の書体の替え：子音と、その上と下の記号の数を見て、ぶつからない形の字形に替える。字は元のまま（後の段が、記号とみる）。
    /// 書体が替える先を持たなければ替えないが、記号の数には数える。並べ替える前に行う。
    fn old_thai(&mut self) -> Result<(), Error> {
        /// 次の上の記号の形と、次の下の記号で替わるもの。
        #[derive(Clone, Copy)]
        struct Next {
            above: Option<ThaiForm>,
            below: Option<ThaiForm>,
        }
        const START: Next = Next { above: None, below: Some(ThaiForm::Down) };
        let (mut next, mut base) = (START, 0usize);
        for i in 0..self.parts.len() {
            self.budget.spend(cost::NORM_CHAR)?;
            let Some(&p) = self.parts.get(i) else { break };
            let (at, form) = match p.c {
                // 異体字の組にした字の後ろには、消したセレクタがある
                _ if p.fixed => {
                    next = START;
                    continue;
                }
                '\u{e01}'..='\u{e2e}' => {
                    base = i;
                    next.above = Some(match p.c {
                        '\u{e1b}' | '\u{e1d}' | '\u{e1f}' => ThaiForm::Left,
                        _ => ThaiForm::Low,
                    });
                    next.below = match p.c {
                        '\u{e0d}' | '\u{e10}' => Some(ThaiForm::Cut),
                        '\u{e0e}' | '\u{e0f}' => Some(ThaiForm::Down),
                        _ => None,
                    };
                    continue;
                }
                '\u{e31}' | '\u{e34}'..='\u{e37}' | '\u{e47}'..='\u{e4e}' => {
                    let now = next.above;
                    next.above = (now == Some(ThaiForm::Left)).then_some(ThaiForm::LeftHigh);
                    (i, now)
                }
                '\u{e38}'..='\u{e3a}' => {
                    let now = next.below;
                    next.below = Some(ThaiForm::Down);
                    (if now == Some(ThaiForm::Cut) { base } else { i }, now)
                }
                _ => {
                    next = START;
                    continue;
                }
            };
            let shaped = form.zip(self.parts.get(at)).and_then(|(form, p)| thai_form(p.c, form));
            for to in shaped.iter().flatten().copied() {
                if let Some(glyph) = self.held(to)?
                    && let Some(p) = self.parts.get_mut(at)
                {
                    (p.glyph, p.fixed) = (glyph, true);
                    break;
                }
            }
        }
        Ok(())
    }

    /// 音節の字か字母を、ほかと合わせない字として足す。
    fn jamo(&mut self, c: char, source: u32) -> Result<(), Error> {
        self.put_part(c, source)?;
        if let Some(p) = self.parts.last_mut() {
            p.alone = true;
        }
        Ok(())
    }

    /// 異体字の組の字形。
    fn sequence(&self, c: char, selector: char) -> Result<Option<GlyphId>, Error> {
        let Some(face) = self.face else { return Ok(None) };
        match face.variant(self.budget, c, selector)? {
            Variant::None => Ok(None),
            Variant::Default => self.held(c),
            Variant::Glyph(g) => Ok(Some(g)),
        }
    }

    /// 字 1 つを、書体が持つ形に分けて `parts` に足す。`deep`（記号の付いた字）なら持つ限り深く、でなければ持つ所まで浅く。どの形でも持たなければ、
    /// そのまま。
    fn split(&mut self, t: CasedChar, deep: bool) -> Result<(), Error> {
        self.budget.spend(cost::NORM_CHAR.saturating_add(cost::UNICODE_DECOMPOSE))?;
        // ハングルの音節の字は、持てば分けない（分けても、記号でない字母は合わせ直さない）
        let deep = deep && !matches!(t.c, '\u{ac00}'..='\u{d7a3}');
        let mut tails = ['\0'; MAX_DECOMPOSED];
        let (mut n, mut head) = (0usize, t.c);
        // 持つ形のうち、選んだもの：頭の字と、後ろの字の数
        let mut best = None;
        for _ in 0..=MAX_DECOMPOSED {
            if (deep || best.is_none()) && self.held(head)?.is_some() {
                best = Some((head, n));
            }
            if !deep && best.is_some() {
                break;
            }
            let Some((a, b)) = decompose_step(head) else { break };
            if let Some(b) = b {
                if self.held(b)?.is_none() {
                    break;
                }
                let Some(slot) = tails.get_mut(n) else { break };
                *slot = b;
                n = n.saturating_add(1);
            }
            head = a;
        }
        let (head, n) = best.unwrap_or((t.c, 0));
        self.put_part(head, t.source)?;
        for &c in tails.get(..n).unwrap_or(&[]).iter().rev() {
            self.put_part(c, t.source)?;
        }
        Ok(())
    }

    fn put_part(&mut self, c: char, source: u32) -> Result<(), Error> {
        self.parts.push(NormPart::new(c, source, self.cluster))
    }

    /// 書体が持つ合成済みの字に合わせる（正準の合成と [`hebrew_form`]。並べたあとの `parts` に、前から詰めて書く）。間の記号に塞がれるかは、並べる
    /// クラスで見る。
    fn recompose(&mut self) -> Result<(), Error> {
        let (mut starter, mut last) = (None::<usize>, 0u8);
        let hebrew = self.item.hebrew_forms && !self.ways.aat;
        let mut to = 0usize;
        for i in 0..self.parts.len() {
            self.budget.spend(cost::NORM_CHAR.saturating_add(cost::UNICODE_COMPOSE))?;
            let Some(&p) = self.parts.get(i) else { break };
            if let Some(at) = starter
                && let Some(&s) = self.parts.get(at)
                && !p.alone
                && !s.alone
                && (to == at.saturating_add(1) || last < p.class)
                && props(p.c).category().is_mark()
                && let Some(c) = compose(s.c, p.c).or_else(|| hebrew_form(s.c, p.c).filter(|_| hebrew))
                && self.held(c)?.is_some()
            {
                if let Some(slot) = self.parts.get_mut(at) {
                    // 異体字の組の字形だった字も、合成済みの字の、ふつうの字形になる
                    (slot.c, slot.fixed) = (c, false);
                    // 裏返した並びでは、後ろの記号の番号のほうが小さいことがある
                    slot.cluster = slot.cluster.min(p.cluster);
                }
                continue;
            }
            if p.class == 0 {
                starter = Some(to);
            }
            last = p.class;
            if let Some(slot) = self.parts.get_mut(to) {
                *slot = p;
            }
            to = to.saturating_add(1);
        }
        self.parts.truncate(to);
        Ok(())
    }

    /// 見る字の全部に、書体の字形か代わりがあるか。
    fn complete(&self) -> Result<bool, Error> {
        for p in self.parts.as_slice() {
            self.budget.spend(cost::NORM_CHAR)?;
            if !p.fixed && is_seen(p.c) && self.held(p.c)?.is_none() && self.borrowed(p.c)?.is_none() {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// まとまりの全部を合成した形（か、それを書体が持つ所まで分けた形）で、書体が全部を持つなら、それに替える。
    fn whole(&mut self, chars: &[CasedChar]) -> Result<(), Error> {
        let Some(first) = chars.first() else { return Ok(()) };
        let mut all: MVec<'b, char> = MVec::new(self.budget);
        nfc(self.budget, chars.iter().map(|t| t.c), &mut all)?;
        self.cluster = self.parts.as_slice().first().map_or(first.source, |p| p.cluster);
        let before = core::mem::replace(&mut self.parts, MVec::new(self.budget));
        for &c in all.as_slice() {
            self.split(CasedChar { c, source: first.source }, false)?;
        }
        self.order_marks()?;
        if !self.complete()? {
            self.parts = before;
        }
        Ok(())
    }

    /// 代わりに描く空白かハイフンの字形。
    fn borrowed(&self, c: char) -> Result<Option<GlyphId>, Error> {
        let Some(s) = stand_in(c) else { return Ok(None) };
        for like in s.glyph {
            if let Some(g) = self.held(like)? {
                return Ok(Some(g));
            }
        }
        Ok(None)
    }

    /// `parts` を字形にして `out` に足す。
    fn put_all(&self, out: &mut MVec<'_, NormChar>) -> Result<(), Error> {
        for p in self.parts.as_slice() {
            self.budget.spend(cost::NORM_CHAR)?;
            let (glyph, flags) = if p.fixed {
                (p.glyph, 0)
            } else {
                let own = self.held(p.c)?;
                match own {
                    Some(g) if is_seen(p.c) || is_line(p.c) && self.item.opens => (g, 0),
                    _ if !is_seen(p.c) && !is_line(p.c) => (own.unwrap_or(GlyphId(0)), norm_flags::HIDDEN),
                    _ => match self.borrowed(p.c)? {
                        Some(g) => (g, norm_flags::STAND_IN),
                        None if is_seen(p.c) => (GlyphId(0), norm_flags::MISSING),
                        None => (own.unwrap_or(GlyphId(0)), norm_flags::HIDDEN),
                    },
                }
            };
            let flags = flags | if p.holds { norm_flags::HOLDS } else { 0 };
            out.push(NormChar { c: p.c, glyph, flags, source: p.source, cluster: p.cluster })?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
