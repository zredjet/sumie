//! 約物の詰め：全角の括弧と句読点が隣り合うとき、どの字を半分の幅に詰めるか（`text-spacing-trim`）。
//!
//! 決めるのは印（どの字を詰めるか）まで。詰めるのは、書体の `halt` を当てる組版の側（`text::shape`）で、書体がその字の詰め幅を
//! 持たなければ、印があっても変わらない。`GPOS` に `chws` を持つ書体では、続けて組む範囲の中の組は `chws` が詰めるので、`halt` を当てるのは
//! 範囲の端と `trim-start` の頭の印だけ（組む側が見る。architecture.md §7.2）。
//!
//! 1. 字を 6 つに分ける（[`PunctShapes::classify`]）。決まった字と、書体の字形の墨の箱で決まる字（`、`・`。`・`，`・`．` は 4 字で 1 つ、
//!    `：` と `；` は 1 字ずつ、`“`・`”`・`‘`・`’` は 4 字で 1 つ）がある
//! 2. 隣り合う 2 字の分類で決める：全角の開きは、前が開き・全角の閉じ・中点なら詰め、全角の閉じは、後ろが閉じか中点なら詰める。`tspan`・
//!    `dx`・`rotate` の境はまたぎ、`x`・`y` の付いた字と、`unicode-bidi` の付いた要素の境（[`TextChar::seam`](super::input::TextChar::seam)）では詰めない
//! 3. 2 字の分類は、どちらも、詰める字を描く書体で見る（隣の字を別の書体が描いても。書体が隣の字を持たなくても）。`text-spacing-trim` の
//!    値も、詰める字の側を見る
//! 4. 値の組が、字の幅を自分で決めていれば（[`OWN_WIDTHS`] の feature か、`font-variant-east-asian` の `proportional-width`）、その組の字は
//!    詰めない（`trim-start` の頭も）。隣の字の組は見ない。書体がその feature を持たなくても同じ
//!
//! どれも Chrome 159 の実測（字ごとの送り。墨の箱は、手で書いた箱の書体で境を読んだ）で、版に入る（determinism.md §8.1）。

use super::book::StyleBook;
use super::input::{Seam, SpacingTrim, TextInput, TextStyle, variants};
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::font::sfnt::Tag;
use crate::font::spec::CjkLang;
use crate::mem::{MVec, Plain};
use crate::unicode::{Category, Script, props};

/// 約物の分類。
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Punct {
    /// 詰めに関わらない
    None,
    /// 全角の開き・閉じ
    WideOpen,
    WideClose,
    /// 全角の中点（`・`・全角の空白など）
    Middle,
    /// 狭い開き・閉じ（自分は詰めないが、隣を詰めさせる）
    NarrowOpen,
    NarrowClose,
}

impl Plain for Punct {}

impl Punct {
    /// 次の全角の開きを詰めさせる。
    fn trims_next(self) -> bool {
        matches!(self, Punct::WideOpen | Punct::WideClose | Punct::Middle | Punct::NarrowOpen)
    }

    /// 前の全角の閉じを詰めさせる。
    fn trims_before(self) -> bool {
        matches!(self, Punct::WideClose | Punct::Middle | Punct::NarrowClose)
    }
}

/// 字形の墨の左右の端と、送り。描くもののない字形は、箱を 0 とする。単位は、3 つと 10 字でそろっていればよい：可変の差分や合成で端数が出る
/// ときは、丸めずに、どれも同じ倍にした整数で渡す（境は、ちょうど半分・4 分の 1 で比べるため）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Ink {
    pub(crate) left: i32,
    pub(crate) right: i32,
    pub(crate) advance: i32,
}

impl Ink {
    fn twice(x: i32) -> i64 {
        i64::from(x).saturating_mul(2)
    }

    /// 墨が送りの左半分に収まる（ちょうど半分も）。
    fn in_left_half(self) -> bool {
        Ink::twice(self.right) <= i64::from(self.advance)
    }

    /// 墨が送りの右半分に収まる。
    fn in_right_half(self) -> bool {
        Ink::twice(self.left) >= i64::from(self.advance)
    }

    /// 左から 1/4 詰めても墨が欠けず、墨の幅が半分まで。
    fn in_middle(self) -> bool {
        Ink::twice(self.left).saturating_mul(2) >= i64::from(self.advance)
            && Ink::twice(self.right).saturating_sub(Ink::twice(self.left)) <= i64::from(self.advance)
    }

    /// 句読点の分類。
    fn class(self) -> Punct {
        if self.in_left_half() {
            Punct::WideClose
        } else if self.in_right_half() {
            Punct::WideOpen
        } else if self.in_middle() {
            Punct::Middle
        } else {
            Punct::None
        }
    }
}

/// 分類のための字形に、`locl` を引く文字の種類。言語の札だけで決まり、区切りの種類は見ない（Chrome 159。PingFang SC の `zh-Hant` の
/// `他說「OK。」` では、`。` の区切りの種類は注音で、`locl` は漢字の記録にしかない）。LangSys は、同じ言語のもの
/// （[`super::lang::font_langs`]）。言語の札がなければ、Chrome は OS の言語で決めるので、日本語とみて固定する。
///
/// 描く字形の `locl` と、詰める `halt` は、どちらも区切りの種類で引く。
pub(crate) fn locl_script(lang: &[u8], cjk: Option<CjkLang>) -> Script {
    match cjk {
        Some(CjkLang::Japanese) => Script::KANA,
        Some(CjkLang::Korean) => Script::HANG,
        None if lang.is_empty() => Script::KANA,
        Some(CjkLang::Simplified | CjkLang::Traditional) | None => Script::HANI,
    }
}

/// 書体 1 つの、約物の字形で決まる分類。書体と、字形を変えるもの（可変の座標・[`locl_script`] と言語の LangSys・合成の太字と斜体）ごとに
/// 1 度作る。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PunctShapes {
    /// `、`・`。`・`，`・`．`
    stops: Punct,
    colon: Punct,
    semicolon: Punct,
    /// 引用符が全角の形か
    wide_quotes: bool,
}

impl Plain for PunctShapes {}

impl PunctShapes {
    /// 詰めない書体。
    pub(crate) const NONE: PunctShapes =
        PunctShapes { stops: Punct::None, colon: Punct::None, semicolon: Punct::None, wide_quotes: false };

    /// `ink` は、10 字の約物の字形の箱を返す：言語で替える feature（`locl`。[`locl_script`]）と可変の差分を当て、太字と斜体の合成を掛けたあとの、
    /// 輪郭の箱（書体にない字は `None`）。
    pub(crate) fn new(mut ink: impl FnMut(char) -> Result<Option<Ink>, Error>) -> Result<PunctShapes, Error> {
        // 4 字は、書体が持つものの分類と送りが 1 つにそろうときだけ、その分類になる（書体にない字も）
        let (mut stops, mut advance) = (None, None);
        for c in ['、', '。', '，', '．'] {
            let Some(i) = ink(c)? else { continue };
            let class = i.class();
            let same = *stops.get_or_insert(class) == class && *advance.get_or_insert(i.advance) == i.advance;
            if !same {
                stops = Some(Punct::None);
                break;
            }
        }
        let class = |i: Option<Ink>| i.map_or(Punct::None, Ink::class);
        Ok(PunctShapes {
            stops: stops.unwrap_or(Punct::None),
            colon: class(ink('：')?),
            semicolon: class(ink('；')?),
            wide_quotes: wide_quotes([ink('“')?, ink('‘')?], [ink('”')?, ink('’')?]),
        })
    }

    /// 字の分類。
    pub(crate) fn classify(&self, c: char) -> Punct {
        match c {
            '、' | '。' | '，' | '．' => self.stops,
            '：' => self.colon,
            '；' => self.semicolon,
            '“' | '‘' if self.wide_quotes => Punct::WideOpen,
            '”' | '’' if self.wide_quotes => Punct::WideClose,
            '“' | '‘' => Punct::NarrowOpen,
            '”' | '’' => Punct::NarrowClose,
            '・' | '\u{b7}' | '\u{2027}' | '\u{3000}' => Punct::Middle,
            _ if is_wide_open(c) => Punct::WideOpen,
            _ if is_wide_close(c) => Punct::WideClose,
            _ => match props(c).category() {
                Category::Ps => Punct::NarrowOpen,
                Category::Pe => Punct::NarrowClose,
                _ => Punct::None,
            },
        }
    }
}

/// いつも全角の開きの字。
fn is_wide_open(c: char) -> bool {
    matches!(c, '〈' | '《' | '「' | '『' | '【' | '〔' | '〖' | '〘' | '〚' | '〝' | '（' | '［' | '｛' | '｟')
}

/// いつも全角の閉じの字。
fn is_wide_close(c: char) -> bool {
    matches!(c, '〉' | '》' | '」' | '』' | '】' | '〕' | '〗' | '〙' | '〛' | '〞' | '〟' | '）' | '］' | '｝' | '｠')
}

/// 書体によっては詰める字か。
fn may_trim(c: char) -> bool {
    is_wide_open(c) || is_wide_close(c) || matches!(c, '、' | '。' | '，' | '．' | '：' | '；' | '“' | '”' | '‘' | '’')
}

/// 書体の引用符が全角の形か。`open` は `“`・`‘`、`close` は `”`・`’` の字形（書体にない字は `None`）。
///
/// 開きと閉じが 1 つずつはあり、開きの墨はどれも右半分に、閉じの墨はどれも左半分にあり、送りが向きごとにそろっているとき。
fn wide_quotes(open: [Option<Ink>; 2], close: [Option<Ink>; 2]) -> bool {
    let all = |two: [Option<Ink>; 2], fits: fn(Ink) -> bool| match two {
        [Some(a), Some(b)] => fits(a) && fits(b) && a.advance == b.advance,
        [Some(a), None] | [None, Some(a)] => fits(a),
        [None, None] => false,
    };
    all(open, Ink::in_right_half) && all(close, Ink::in_left_half)
}

/// 字の幅を自分で決める feature。1 つでも当てる（同じ名前は、後に書いた値が 0 でない）値の組の字は、詰めない（Chrome 159 で、登録された名前など
/// 約 130 を振って読んだ。`fwid`・`ruby`・`vert`・`chws`・`kern` などでは詰める）。
pub(super) static OWN_WIDTHS: [Tag; 9] = [
    Tag(*b"halt"),
    Tag(*b"hwid"),
    Tag(*b"palt"),
    Tag(*b"pwid"),
    Tag(*b"qwid"),
    Tag(*b"twid"),
    Tag(*b"valt"),
    Tag(*b"vhal"),
    Tag(*b"vpal"),
];

/// 値の組 `no` の詰め方。幅を自分で決める組と、番号の外れた組は `space-all`。
fn wish(book: &mut StyleBook<'_>, input: &TextInput<'_>, no: u32) -> Result<SpacingTrim, Error> {
    let trims = |s: &&TextStyle| s.trim != SpacingTrim::SpaceAll && s.variants & variants::PROPORTIONAL_WIDTH == 0;
    let Some(style) = input.style(no).filter(trims) else { return Ok(SpacingTrim::SpaceAll) };
    Ok(if book.widths(input, style)?.own { SpacingTrim::SpaceAll } else { style.trim })
}

/// 字ごとの、詰める印。`shapes` は、もとの字（[`TextInput::chars`]）の番号から、その字を描く書体の [`PunctShapes`] を返す（詰めうる字に
/// 1 度ずつだけ聞く。答えは呼び手が覚える）。
///
/// `trim-start` の全体の頭の開きも詰める：全体の 1 字目が全角の開きか `“`・`‘`（書体の形は見ない）で、2 字目から後ろに `x`・`y` の付いた
/// 字が 1 つもないとき。
///
/// `book` は、[`super::item::TextItems::new`] に渡したものと同じ、文書に 1 つのもの（長い `font-feature-settings` を多くの `text` が受け継いでも、
/// 読むのは範囲ごとに 1 度だけ）。
pub(crate) fn trimmed<'b>(
    budget: &'b Budget<'b>,
    input: &TextInput<'_>,
    book: &mut StyleBook<'_>,
    mut shapes: impl FnMut(usize) -> Result<PunctShapes, Error>,
) -> Result<MVec<'b, bool>, Error> {
    let mut out: MVec<'b, bool> = MVec::new(budget);
    // 前に見た値の組と、その詰め方
    let mut known: Option<(u32, SpacingTrim)> = None;
    let mut head = false;
    // 前の字と、その書体（詰めうる字だけ）
    let mut before: Option<(char, Option<PunctShapes>)> = None;
    let mut chunks = false;
    for (i, c) in input.chars.iter().enumerate() {
        budget.spend(cost::PUNCT)?;
        let wish = match known.filter(|&(no, _)| no == c.style) {
            _ if !may_trim(c.c) => SpacingTrim::SpaceAll,
            Some((_, wish)) => wish,
            None => {
                budget.spend(cost::OP_STEP)?;
                let wish = wish(book, input, c.style)?;
                known = Some((c.style, wish));
                wish
            }
        };
        let asked = wish != SpacingTrim::SpaceAll;
        head |= i == 0 && wish == SpacingTrim::TrimStart;
        let own = if asked { Some(shapes(i)?) } else { None };
        let mut trim = false;
        if let Some((first, first_own)) = before.filter(|_| !c.placed && c.seam == Seam::None) {
            trim = own.is_some_and(|s| s.classify(c.c) == Punct::WideOpen && s.classify(first).trims_next());
            if first_own.is_some_and(|s| s.classify(first) == Punct::WideClose && s.classify(c.c).trims_before())
                && let Some(slot) = out.last_mut()
            {
                *slot = true;
            }
        }
        out.push(trim)?;
        chunks |= i > 0 && c.placed;
        before = Some((c.c, own));
    }
    if let Some(first) = input.chars.first()
        && head
        && !chunks
        && (is_wide_open(first.c) || matches!(first.c, '“' | '‘'))
        && let Some(slot) = out.get_mut(0)
    {
        *slot = true;
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
