//! 文字の種類の区切り（UAX #24 の Script と Script_Extensions）と、種類から書体の札（OpenType の Script のタグ）への写し。
//!
//! 規則は Chrome 159 に合わせた（字ごとに種類の札を読める書体で、日本語・括弧・各国の字の乱数の文を照らした）。
//!
//! - 種類は `text` 要素の全体で決める。値の違い（`tspan`）や `x` の境は、ここでは見ない
//! - どの字も U+00FF 以下か、横線・引用符・3 点リーダーなど（U+2010〜2027）と U+FFFC なら、全体がラテン
//! - どの種類とも使う字（数字・約物）と、前を受け継ぐ字（結合の記号）は、前に付く。頭にあれば後ろに付く
//! - ただし、どの種類とも使う字のすぐ後ろに、使う種類の決まった記号が付いていれば、記号の種類の字とみる（`1` ＋ U+0342 はギリシャ文字）
//! - 使う種類がいくつか決まっている字（`「`・`ー`・`、` など）は、今の候補と重ねる。重ならなければ、そこで切る。終わりに 1 つに
//!   絞れなければ、[`ORDER`] の順で選ぶ（この順にない種類だけなら、4 文字の名前の順）
//! - 閉じ括弧は、対になる開き括弧の種類を受ける。漢字・かな・注音の間では受けず、今の種類のまま続ける
//! - ひらがなとかたかなは分けない（書体の札が同じ）
//! - 字のまとまりの途中では切らない（ラテン文字にタイの記号を付けた並びや、漢字に半角の濁点を付けた
//!   並びのような、つづりにならないものだけが Chrome と違う）
//!
//! 絵文字の前後では切らない。絵文字は多くが別の書体になり、そこで切れる。

use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::font::sfnt::Tag;
use crate::mem::{MVec, Plain};
use crate::unicode::cluster::Breaker;
use crate::unicode::{Break, Category, Props, Script, props};

/// 同じ種類の字の並び。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ScriptRun {
    /// 終わりの次の字の番号（始まりは、前の並びの終わり）
    pub(crate) end: u32,
    /// 種類。ひらがなは [`Script::KANA`]、どの種類とも決まらなければ [`Script::COMMON`]
    pub(crate) script: Script,
    pub(crate) pad: [u8; 3],
}

impl Plain for ScriptRun {}

/// 候補が 1 つに絞れないときに選ぶ順（版に入る定数。determinism.md §8.1）。Chrome 159 で、候補の集まり 62 個の答えの
/// どれとも合う順（結合の記号の集まりには、データの版が違うとみられるものがあり、数字や約物に付いた記号だけの文で違いうる）。
#[rustfmt::skip]
const ORDER_TAGS: [[u8; 4]; 76] = [
    *b"Arab", *b"Armn", *b"Cher", *b"Ethi", *b"Adlm", *b"Beng", *b"Bopo", *b"Bugi", *b"Copt", *b"Cyrl", *b"Deva", *b"Dogr", *b"Gara", *b"Geor", *b"Glag", *b"Gong", *b"Gonm",
    *b"Gran", *b"Grek", *b"Gujr", *b"Gukh", *b"Guru", *b"Hang", *b"Hani", *b"Hira", *b"Hung", *b"Cari", *b"Java", *b"Kana", *b"Khoj", *b"Knda",
    *b"Kthi", *b"Limb", *b"Lisu", *b"Lyci", *b"Lydi", *b"Mahj", *b"Mero", *b"Mlym", *b"Modi", *b"Mong", *b"Mymr", *b"Kali", *b"Nand", *b"Newa",
    *b"Nkoo", *b"Onao", *b"Orkh", *b"Avst", *b"Orya", *b"Phag", *b"Rohg", *b"Samr", *b"Shrd", *b"Sind", *b"Sinh", *b"Sylo", *b"Syrc", *b"Takr",
    *b"Taml", *b"Tang", *b"Telu", *b"Tglg", *b"Buhd", *b"Hano", *b"Tagb", *b"Thaa", *b"Thai", *b"Latn", *b"Tibt", *b"Tirh", *b"Toto", *b"Tutg",
    *b"Yezi", *b"Yiii", *b"Cprt",
];

/// [`ORDER_TAGS`] を種類の番号にしたもの。
pub(crate) static ORDER: [Script; 76] = Script::all_named(&ORDER_TAGS);

/// 本来が右から左の文字の種類（ここにないものは、左から右）。`hb-shape` 15.2.0 の実測（単位 M）。
#[rustfmt::skip]
static RIGHTWARD: [Script; 36] = Script::all_named(&[
    *b"Adlm", *b"Arab", *b"Armi", *b"Avst", *b"Chrs", *b"Cprt", *b"Elym", *b"Gara", *b"Hatr", *b"Hebr", *b"Khar", *b"Lydi", *b"Mand", *b"Mani", *b"Mend", *b"Merc", *b"Mero",
    *b"Narb", *b"Nbat", *b"Nkoo", *b"Orkh", *b"Ougr", *b"Palm", *b"Phli", *b"Phlp", *b"Phnx", *b"Prti", *b"Rohg", *b"Samr", *b"Sarb", *b"Sidt", *b"Sogd", *b"Sogo", *b"Syrc",
    *b"Thaa", *b"Yezi",
]);

/// どちらの向きの区切りでも、その向きのまま組む文字の種類。
static EITHER_WAY: [Script; 4] = Script::all_named(&[*b"Hung", *b"Ital", *b"Runr", *b"Tfng"]);

/// 文字の種類の本来の向きが、右から左か（どちらの向きでも組むものは偽）。
pub(crate) fn rightward(script: Script) -> bool {
    RIGHTWARD.contains(&script)
}

/// 向き `rtl`（右から左か）の区切り `chars` を、字の並びを裏返してから、文字の種類 `script` の本来の向きで組むか（`hb-shape` 15.2.0）。右から左の
/// 種類を左から右に組む区切りに、十進の数字か国旗の字があって、字（L の分類）がなければ、裏返さずに左から右のまま組む（`א12` の `12`）。
pub(crate) fn turns<T>(
    budget: &Budget<'_>,
    script: Script,
    rtl: bool,
    chars: &[T],
    read: impl Fn(&T) -> char,
) -> Result<bool, Error> {
    if EITHER_WAY.contains(&script) || rightward(script) == rtl {
        return Ok(false);
    }
    let (mut letter, mut number) = (false, false);
    for c in chars.iter().filter(|_| !rtl) {
        budget.spend(cost::UNICODE_PROPS)?;
        let p = props(read(c));
        letter |= matches!(p.category(), Category::Lu | Category::Ll | Category::Lt | Category::Lm | Category::Lo);
        number |= p.category() == Category::Nd || p.grapheme_break() == Break::RegionalIndicator;
    }
    Ok(letter || !number)
}

/// 裏返すときに前の字から離さない字か（`hb-shape` 15.2.0 の実測）：結合の記号（種類 M）・ZWJ・ZWJ のすぐ後ろの絵文字・国旗の 2 つ目・肌の色・
/// U+FF9E・FF9F・タグの字。UAX #29 のまとまりとは違う（ZWNJ・ハングルの字母・U+0E33・子音のつながり・前置きの字の後ろの字は離れる）。
pub(crate) struct Followers {
    /// 前の字が ZWJ
    joiner: bool,
    /// 国旗の組の 1 つ目を見た
    flag: bool,
}

impl Followers {
    pub(crate) const NEW: Followers = Followers { joiner: false, flag: false };

    /// 次の字 `c` が、前の字に続くか（並びの頭の字は、続くと答えても離す）。
    pub(crate) fn follows(&mut self, c: char) -> bool {
        let p = props(c);
        let regional = p.grapheme_break() == Break::RegionalIndicator;
        let second = regional && self.flag;
        self.flag = regional && !second;
        let joined = core::mem::replace(&mut self.joiner, c == '\u{200d}') && p.pictographic();
        let extends = matches!(
            c,
            '\u{200d}' | '\u{1f3fb}'..='\u{1f3ff}' | '\u{ff9e}' | '\u{ff9f}' | '\u{e0020}'..='\u{e007f}'
        );
        p.category().is_mark() || extends || joined || second
    }
}

/// 裏返す単位（離さない字の続き。[`Followers`]）の、初めの字の番号を `heads` に入れる（空にしてから）。
pub(crate) fn turning_heads<T>(
    budget: &Budget<'_>,
    chars: &[T],
    letter: impl Fn(&T) -> char,
    heads: &mut MVec<'_, u32>,
) -> Result<(), Error> {
    heads.clear();
    let mut followers = Followers::NEW;
    for (k, c) in (0u32..).zip(chars) {
        budget.spend(cost::UNICODE_PROPS)?;
        if !followers.follows(letter(c)) || k == 0 {
            heads.push(k)?;
        }
    }
    Ok(())
}

/// 開き括弧の積み上げの深さ（版に入る定数。Chrome 159 の実測。超えたら、いちばん外の括弧から忘れる）。これがないと、対を探す手間が
/// 字の数の 2 乗になる。
pub(crate) const MAX_BRACKETS: usize = 32;

/// 種類の集まり（番号のビット）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ScriptSet([u64; 4]);

impl ScriptSet {
    const EMPTY: ScriptSet = ScriptSet([0; 4]);

    fn bit(s: Script) -> (usize, u64) {
        let n = s.number();
        (usize::from(n >> 6), 1u64.checked_shl(u32::from(n & 63)).unwrap_or(0))
    }

    fn one(s: Script) -> ScriptSet {
        let mut out = ScriptSet::EMPTY;
        out.add(s);
        out
    }

    fn add(&mut self, s: Script) {
        let (word, bit) = ScriptSet::bit(kana(s));
        if let Some(w) = self.0.get_mut(word) {
            *w |= bit;
        }
    }

    fn has(self, s: Script) -> bool {
        let (word, bit) = ScriptSet::bit(s);
        self.0.get(word).is_some_and(|w| w & bit != 0)
    }

    fn both(self, other: ScriptSet) -> ScriptSet {
        let mut out = self;
        for (a, b) in out.0.iter_mut().zip(other.0) {
            *a &= b;
        }
        out
    }

    fn is_empty(self) -> bool {
        self == ScriptSet::EMPTY
    }
}

/// ひらがなは、かたかなとみる。
fn kana(s: Script) -> Script {
    if s == Script::HIRA { Script::KANA } else { s }
}

/// 漢字・かな・注音（括弧の対の種類を、互いに受けない）。
fn east_asian(s: Script) -> bool {
    s == Script::HANI || s == Script::KANA || s == Script::BOPO
}

/// 全角の開き括弧で、Unicode のデータではどの種類とも使うもの。Chrome は、漢字・かななどの字と同じに扱う（ラテン文字の後ろの `（` は
/// 後ろに付く。閉じ括弧はそうしない）。
pub(crate) fn wide_open(c: char) -> bool {
    matches!(c, '\u{2329}' | '\u{fe59}' | '\u{fe5b}' | '\u{fe5d}' | '\u{ff08}' | '\u{ff3b}' | '\u{ff5b}' | '\u{ff5f}')
}

/// 全体がこの字だけなら、ラテン文字の文とみる。
fn plain_latin(c: char) -> bool {
    matches!(c, '\0'..='\u{ff}' | '\u{2010}'..='\u{2027}' | '\u{fffc}')
}

/// 積んだ開き括弧。
#[derive(Debug, Clone, Copy)]
struct OpenBracket {
    /// 対の印（[`bracket`]）
    key: char,
    /// 開き括弧の入った並びの番号
    run: usize,
}

/// 開き括弧の積み上げ（深さの上限を超えたら、いちばん外から忘れる輪）。
struct Opens {
    ring: [OpenBracket; MAX_BRACKETS],
    /// いちばん外の位置と、数
    first: usize,
    len: usize,
}

impl Opens {
    fn slot(&self, k: usize) -> usize {
        self.first.wrapping_add(k) % MAX_BRACKETS
    }

    fn push(&mut self, open: OpenBracket) {
        let at = self.slot(self.len);
        if let Some(s) = self.ring.get_mut(at) {
            *s = open;
        }
        if self.len < MAX_BRACKETS {
            self.len = self.len.saturating_add(1);
        } else {
            self.first = self.slot(1);
        }
    }

    /// 対になる、いちばん内の開き括弧。それより内のものは捨て、当たったものは残す（Chrome と同じ。余った閉じ括弧は、もう 1 度それに当たる）。
    fn find(&mut self, key: char) -> Option<OpenBracket> {
        for k in (0..self.len).rev() {
            let o = *self.ring.get(self.slot(k))?;
            if o.key == key {
                self.len = k.saturating_add(1);
                return Some(o);
            }
        }
        None
    }
}

/// 今の並びの途中の状態。
struct Current {
    /// 残っている候補（空は、まだ決まらない）
    set: ScriptSet,
    /// 種類の決まった字があれば、その種類（候補に残っている間、これを選ぶ）
    own: Option<Script>,
    /// 使う種類が 1 つだけの、共通の字（`〆`・`㍻`）の種類。ほかに手がかりがなければ、これにする
    hint: Option<Script>,
}

impl Current {
    const NEW: Current = Current { set: ScriptSet::EMPTY, own: None, hint: None };

    /// 候補から 1 つ選ぶ。
    fn pick(&self) -> Script {
        if self.set.is_empty() {
            return self.hint.unwrap_or(Script::COMMON);
        }
        if let Some(s) = self.own.filter(|&s| self.set.has(s)) {
            return s;
        }
        let listed = ORDER.iter().copied().find(|&s| self.set.has(s));
        // 順にない種類だけが残る字は、U+10AF2（マニ文字・古ウイグル文字）と U+12550（楔形文字）だけ
        listed.or_else(|| Script::all().find(|&s| self.set.has(s))).unwrap_or(Script::COMMON)
    }
}

/// `chars`（字は `letter` で読む）を文字の種類で区切り、`out` の後ろに足す（番号は `chars` の頭から）。手間は字の数に比例する（[`cost::SCRIPT_CHAR`]・
/// 種類がいくつかある字の [`cost::SCRIPT_SET`]・閉じ括弧の [`cost::SCRIPT_CLOSE`]）。
///
/// 全部がラテンとみなす字（数字・ASCII の記号など）なら、全体をラテン文字とする。ただし、2 字目からに `moved`（`x`・`y` を書いた字）があるか、
/// `directed`（[`TextInput::directed`](super::input::TextInput::directed)）なら、ふつうの道で決める：数字と記号だけの文は、種類の決まらない並び（書体の札は `DFLT`）に
/// なる（Chrome 159）。
pub(crate) fn script_runs<T>(
    budget: &Budget<'_>,
    chars: &[T],
    letter: impl Fn(&T) -> char,
    (moved, directed): (impl Fn(&T) -> bool, bool),
    out: &mut MVec<'_, ScriptRun>,
) -> Result<(), Error> {
    let base = out.len();
    let mut latin = !directed;
    let mut n = 0u32;
    for c in chars {
        budget.spend(cost::OP_STEP)?;
        latin &= plain_latin(letter(c)) && (n == 0 || !moved(c));
        n = n.checked_add(1).ok_or_else(|| budget.too_large())?;
    }
    if n == 0 {
        return Ok(());
    }
    if latin {
        return out.push(ScriptRun { end: n, script: Script::LATN, pad: [0; 3] });
    }
    let mut opens = Opens { ring: [OpenBracket { key: '\0', run: 0 }; MAX_BRACKETS], first: 0, len: 0 };
    let mut breaker = Breaker::new();
    let mut now = Current::NEW;
    // 前の字が開き括弧なら、その対の印（入った並びの番号は、その字で切るかが決まってから積む）
    let mut opened = None;
    let nexts = chars.iter().skip(1).map(Some).chain(core::iter::once(None));
    for ((i, c), next) in (0u32..).zip(chars.iter().map(&letter)).zip(nexts) {
        budget.spend(cost::SCRIPT_CHAR)?;
        if let Some(key) = opened.take() {
            opens.push(OpenBracket { key, run: out.len().saturating_sub(base) });
        }
        let p = props(c);
        let whole = breaker.next(p);
        // 前を受け継ぐ字は、自分では何も決めない
        if p.script() == Script::INHERITED {
            continue;
        }
        let mut own = Some(kana(p.script())).filter(|&s| s != Script::COMMON);
        let mut set = ScriptSet::EMPTY;
        let mut matched = None;
        match bracket(c, p) {
            Some((false, key)) => {
                budget.spend(cost::SCRIPT_CLOSE)?;
                matched = opens.find(key);
                // 対が同じ並びの中なら、そのまま前に付く
                let run = out.len().saturating_sub(base);
                let outer = matched.filter(|o| o.run != run).and_then(|o| out.get(base.saturating_add(o.run)));
                if let Some(s) = outer.map(|r| r.script).filter(|&s| s != Script::COMMON) {
                    budget.spend(cost::SCRIPT_PICK)?;
                    let picked = now.pick();
                    if !now.set.is_empty() && east_asian(s) && east_asian(picked) {
                        now.own = Some(picked);
                        now.set = ScriptSet::one(picked);
                        continue;
                    }
                    (set, own) = (ScriptSet::one(s), Some(s));
                }
            }
            open => opened = open.map(|(_, key)| key),
        }
        if matched.is_none() {
            set_of(budget, p, &mut set)?;
        }
        if own.is_none() && (set.is_empty() || p.scripts().nth(1).is_none()) {
            // 使う種類が決まっていない共通の字：すぐ後ろに記号が付いていれば、記号を使う種類の字とみる
            let hint = set;
            set = ScriptSet::EMPTY;
            if let Some(mark) = next.map(|c| props(letter(c))).filter(|p| p.script() == Script::INHERITED) {
                set_of(budget, mark, &mut set)?;
            }
            if set.is_empty() && wide_open(c) {
                for s in [Script::BOPO, Script::HANG, Script::HANI, Script::KANA, Script::YIII] {
                    set.add(s);
                }
            }
            if set.is_empty() {
                if !hint.is_empty() && now.set.is_empty() && now.hint.is_none() {
                    now.hint = p.scripts().next().map(kana);
                }
                continue;
            }
        }
        if now.set.is_empty() {
            (now.set, now.own) = (set, own);
            continue;
        }
        let both = now.set.both(set);
        if !both.is_empty() {
            now.set = both;
            now.own = now.own.filter(|&s| both.has(s)).or(own.filter(|&s| both.has(s)));
        } else if whole {
            budget.spend(cost::SCRIPT_PICK)?;
            out.push(ScriptRun { end: i, script: now.pick(), pad: [0; 3] })?;
            now = Current { set, own, hint: None };
        }
    }
    budget.spend(cost::SCRIPT_PICK)?;
    out.push(ScriptRun { end: n, script: now.pick(), pad: [0; 3] })
}

/// 属性 `p` の字を使う種類の集まり（共通・継承だけなら空のまま）。
fn set_of(budget: &Budget<'_>, p: Props, set: &mut ScriptSet) -> Result<(), Error> {
    for (k, s) in p.scripts().enumerate() {
        if k == 1 {
            budget.spend(cost::SCRIPT_SET)?;
        }
        if s != Script::COMMON && s != Script::INHERITED {
            set.add(s);
        }
    }
    Ok(())
}

/// 対になる括弧（UAX #9 の Bidi_Paired_Bracket）なら、開きかどうかと、対の印（開き括弧の字。正準の分解が同じ `\u{2329}` と `〈` は同じ印）。
///
/// 対は UnicodeData.txt から決まる：種類が Ps か Pe の字のうち、向きの種類が ON で、左右を写す字（Bidi_Mirrored）。18.0.0 には 65 組
/// あり、閉じは、下の 6 つのほかは開きの次の字。そのうち自分の種類を持つもの（チベット文字の 2 組とオガム文字の 1 組）は、文字と同じに扱うので
/// 入れない（Chrome 159 と同じ）。
pub(crate) fn bracket(c: char, p: Props) -> Option<(bool, char)> {
    if p.script() != Script::COMMON {
        return None;
    }
    let (open, first) = match p.category() {
        Category::Ps => (true, c),
        Category::Pe => (
            false,
            match c {
                ']' => '[',
                '}' => '{',
                '\u{ff3d}' => '\u{ff3b}',
                '\u{ff5d}' => '\u{ff5b}',
                '\u{298e}' => '\u{298f}',
                '\u{2990}' => '\u{298d}',
                _ => u32::from(c).checked_sub(1).and_then(char::from_u32)?,
            },
        ),
        _ => return None,
    };
    match first {
        // 左右を写さないもの：下付きの引用符・アラビア文字の飾りの括弧・縦書きの形
        '\u{201a}'
        | '\u{201e}'
        | '\u{2e42}'
        | '\u{301d}'
        | '\u{301e}'
        | '\u{fd3d}'
        | '\u{fd3f}'
        | '\u{fe17}'
        | '\u{fe35}'..='\u{fe48}' => None,
        '\u{2329}' => Some((open, '\u{3008}')),
        _ => Some((open, first)),
    }
}

/// 書体の札（OpenType の Script のタグ）を、試す順に。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ScriptTags {
    tags: [Tag; 3],
    len: usize,
}

impl ScriptTags {
    pub(crate) fn as_slice(&self) -> &[Tag] {
        self.tags.get(..self.len).unwrap_or(&[])
    }
}

/// 札が、ISO 15924 の名前を小文字にしたものと違う種類（出どころ：OpenType 1.9.1 の「Script tags」。新しい札から順に試すのは
/// `hb-shape` 15.2.0 と Chrome 159 の実測）。
#[rustfmt::skip]
const SPECIAL_TAGS: [([u8; 4], &[[u8; 4]]); 15] = [
    (*b"Beng", &[*b"bng3", *b"bng2", *b"beng"]),
    (*b"Deva", &[*b"dev3", *b"dev2", *b"deva"]),
    (*b"Gujr", &[*b"gjr3", *b"gjr2", *b"gujr"]),
    (*b"Guru", &[*b"gur3", *b"gur2", *b"guru"]),
    (*b"Hira", &[*b"kana"]),
    (*b"Knda", &[*b"knd3", *b"knd2", *b"knda"]),
    (*b"Laoo", &[*b"lao "]),
    (*b"Mlym", &[*b"mlm3", *b"mlm2", *b"mlym"]),
    (*b"Mymr", &[*b"mym2", *b"mymr"]),
    (*b"Nkoo", &[*b"nko "]),
    (*b"Orya", &[*b"ory3", *b"ory2", *b"orya"]),
    (*b"Taml", &[*b"tml3", *b"tml2", *b"taml"]),
    (*b"Telu", &[*b"tel3", *b"tel2", *b"telu"]),
    (*b"Vaii", &[*b"vai "]),
    (*b"Yiii", &[*b"yi  "]),
];

/// 種類の書体の札を、試す順に。どの種類とも決まらない並びは `DFLT`。どれも書体になければ、`DFLT`・`dflt`・`latn` の順に見るのは、表を
/// 読む側（`ot`）。
pub(crate) fn font_scripts(script: Script) -> ScriptTags {
    let iso = script.tag();
    let mut out = ScriptTags { tags: [Tag(*b"DFLT"); 3], len: 1 };
    if [Script::COMMON, Script::INHERITED, Script::UNKNOWN].contains(&script) {
        return out;
    }
    match SPECIAL_TAGS.iter().find(|r| r.0 == iso) {
        Some((_, tags)) => {
            out.len = tags.len().min(3);
            for (slot, t) in out.tags.iter_mut().zip(tags.iter()) {
                *slot = Tag(*t);
            }
        }
        None => out.tags = [Tag(iso.map(super::lang::lower)); 3],
    }
    out
}

#[cfg(test)]
mod tests;
