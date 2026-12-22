//! Unicode の表と、それで決まる区切り・分解と合成・大文字への写し（architecture.md §7.2）。
//!
//! 表（[`tables`]）は、Unicode 18.0.0 の文字のデータベースから `sumie-tools` の `gen-unicode` が作る（手で変えない。出どころと
//! ライセンスは `README.md`）。std の Unicode の関数は版がツールチェーンで変わるので使わない（determinism.md §4.3）。
//!
//! - 字 1 つの属性：[`props`]（種類・結合のクラス・文字の種類・見えない字・右から左の字）
//! - 字のまとまりの区切り：[`cluster::clusters`]（UAX #29 の拡張書記素クラスタ）
//! - 正準の分解と合成・結合の記号の並べ替え：[`norm`]（UAX #15。互換の分解はしない）
//! - 大文字への写し：[`case::upper`]（1 → 多と、トルコ語・アゼルバイジャン語の i）・小文字 [`case::lower`]・語頭の大文字 [`case::title`]
//!
//! 長さに比例する仕事をする口（区切り・並べ替え・文字列の分解と合成）は自分で手間を払う。字 1 つを引く口は払わないので、呼び手が
//! `cost` の「U」の係数で払う。

pub(crate) mod case;
pub(crate) mod cluster;
pub(crate) mod norm;
mod tables;

use crate::mem::{Plain, lower_bound};

/// 字のまとまり（UAX #29 の拡張書記素クラスタ）：文の中の字（符号位置）の番号の範囲（`start` から `end` の前
/// まで）。1 つのまとまりの中では書体を替えず（F）、位置と `letter-spacing` もまとまりごとに割り当てる（L）。U が区切り、F・H・L が使う。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Cluster {
    pub(crate) start: u32,
    pub(crate) end: u32,
}

impl Plain for Cluster {}

/// 字の種類（General_Category）。並びは表の中の番号（`gen-unicode` の `CATEGORIES` と同じ）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Category {
    /// 割り当てのない符号位置
    Cn,
    Cc,
    Cf,
    /// 私用の字
    Co,
    /// 代用符号位置（`char` にはない）
    Cs,
    Ll,
    Lm,
    Lo,
    Lt,
    Lu,
    Mc,
    Me,
    Mn,
    Nd,
    Nl,
    No,
    Pc,
    Pd,
    Pe,
    Pf,
    Pi,
    Po,
    Ps,
    Sc,
    Sk,
    Sm,
    So,
    Zl,
    Zp,
    Zs,
}

impl Plain for Category {}

/// 表の番号の順の種類と、その名前（UCD の短い名前）。
static CATEGORIES: [(Category, [u8; 2]); 30] = [
    (Category::Cn, *b"Cn"),
    (Category::Cc, *b"Cc"),
    (Category::Cf, *b"Cf"),
    (Category::Co, *b"Co"),
    (Category::Cs, *b"Cs"),
    (Category::Ll, *b"Ll"),
    (Category::Lm, *b"Lm"),
    (Category::Lo, *b"Lo"),
    (Category::Lt, *b"Lt"),
    (Category::Lu, *b"Lu"),
    (Category::Mc, *b"Mc"),
    (Category::Me, *b"Me"),
    (Category::Mn, *b"Mn"),
    (Category::Nd, *b"Nd"),
    (Category::Nl, *b"Nl"),
    (Category::No, *b"No"),
    (Category::Pc, *b"Pc"),
    (Category::Pd, *b"Pd"),
    (Category::Pe, *b"Pe"),
    (Category::Pf, *b"Pf"),
    (Category::Pi, *b"Pi"),
    (Category::Po, *b"Po"),
    (Category::Ps, *b"Ps"),
    (Category::Sc, *b"Sc"),
    (Category::Sk, *b"Sk"),
    (Category::Sm, *b"Sm"),
    (Category::So, *b"So"),
    (Category::Zl, *b"Zl"),
    (Category::Zp, *b"Zp"),
    (Category::Zs, *b"Zs"),
];

impl Category {
    /// 結合の記号（Mn・Mc・Me）か。
    #[allow(dead_code, reason = "F・H が使う")]
    pub(crate) fn is_mark(self) -> bool {
        matches!(self, Category::Mn | Category::Mc | Category::Me)
    }
}

/// 文字の種類（Script）。番号は表の中だけのもので、版で変わる（外へは [`Script::tag`] を出す）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Script(u8);

impl Plain for Script {}

#[allow(dead_code, reason = "H が使う")]
impl Script {
    /// どの文字の種類とも使う字（Zyyy。数字・約物・記号）。
    pub(crate) const COMMON: Script = Script(0);
    /// 前の字の種類を受け継ぐ字（Zinh。結合の記号）。
    pub(crate) const INHERITED: Script = Script(1);
    /// 種類のわからない字（Zzzz。割り当てのない符号位置・私用の字）。
    pub(crate) const UNKNOWN: Script = Script(2);

    // 区切りと札の決めで名指しする種類（番号は表が決めるので、名前から引く。試験が、名前のとおりか照らす）
    pub(crate) const BOPO: Script = Script::named(*b"Bopo");
    pub(crate) const GREK: Script = Script::named(*b"Grek");
    pub(crate) const HANG: Script = Script::named(*b"Hang");
    pub(crate) const HANI: Script = Script::named(*b"Hani");
    pub(crate) const HIRA: Script = Script::named(*b"Hira");
    pub(crate) const KANA: Script = Script::named(*b"Kana");
    pub(crate) const LATN: Script = Script::named(*b"Latn");
    pub(crate) const YIII: Script = Script::named(*b"Yiii");

    /// 名前から（組み立てのときだけ）。
    const fn named(tag: [u8; 4]) -> Script {
        let want = u32::from_be_bytes(tag);
        let mut rest: &[[u8; 4]] = &tables::SCRIPT_TAGS;
        let mut no = 0u8;
        while let [t, tail @ ..] = rest {
            if u32::from_be_bytes(*t) == want {
                return Script(no);
            }
            rest = tail;
            no = no.saturating_add(1);
        }
        Script::UNKNOWN
    }

    /// 名前の並びから（組み立てのときだけ）。
    pub(crate) const fn all_named<const N: usize>(tags: &[[u8; 4]; N]) -> [Script; N] {
        let mut out = [Script::UNKNOWN; N];
        let (mut to, mut from): (&mut [Script], &[[u8; 4]]) = (&mut out, tags);
        while let ([slot, slots @ ..], [t, rest @ ..]) = (to, from) {
            *slot = Script::named(*t);
            (to, from) = (slots, rest);
        }
        out
    }

    /// 表の種類の全部（番号の順）。
    pub(crate) fn all() -> impl Iterator<Item = Script> {
        (0..=u8::MAX).zip(tables::SCRIPT_TAGS.iter()).map(|(n, _)| Script(n))
    }

    /// 表の中の番号（集まりをビットで持つのに使う。版で変わるので、外へ出さず、順も決めない）。
    pub(crate) fn number(self) -> u8 {
        self.0
    }

    /// ISO 15924 の 4 文字の名前（`Latn` など。OpenType の文字の種類の名前は、使う単位がこれから写す）。
    pub(crate) fn tag(self) -> [u8; 4] {
        tables::SCRIPT_TAGS.get(usize::from(self.0)).copied().unwrap_or(*b"Zzzz")
    }
}

/// 字のまとまりの区切りの属性（Grapheme_Cluster_Break）。並びは表の中の番号（`gen-unicode` の `BREAKS` と同じ）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Break {
    Other,
    Cr,
    Lf,
    Control,
    Extend,
    Zwj,
    RegionalIndicator,
    Prepend,
    SpacingMark,
    L,
    V,
    T,
    Lv,
    Lvt,
}

impl Plain for Break {}

static BREAKS: [Break; 14] = [
    Break::Other,
    Break::Cr,
    Break::Lf,
    Break::Control,
    Break::Extend,
    Break::Zwj,
    Break::RegionalIndicator,
    Break::Prepend,
    Break::SpacingMark,
    Break::L,
    Break::V,
    Break::T,
    Break::Lv,
    Break::Lvt,
];

/// インド系の子音のつながりの属性（Indic_Conjunct_Break）。並びは表の中の番号。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Conjunct {
    None,
    Consonant,
    Extend,
    Linker,
}

impl Plain for Conjunct {}

static CONJUNCTS: [Conjunct; 4] = [Conjunct::None, Conjunct::Consonant, Conjunct::Extend, Conjunct::Linker];

// 属性の旗（`gen-unicode` の `FLAG_*` と同じ）
const IGNORABLE: u8 = 1;
const RTL: u8 = 2;
const PICTOGRAPHIC: u8 = 4;
const DECOMPOSES: u8 = 8;
const UPPER: u8 = 16;
const UPPER_MANY: u8 = 32;

/// 字 1 つの属性（表の 1 行：種類・結合のクラス・文字の種類・Script_Extensions の番号・区切り・子音のつながり・旗）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Props {
    row: [u8; 7],
}

impl Plain for Props {}

/// [`Props::scripts`] の数の上限（いちばん多いのは U+0965）。
#[allow(dead_code, reason = "H が、文字の種類の区切りの手間に使う")]
pub(crate) const MAX_SCRIPTS: usize = 23;

/// `c` の属性を引く（3 段の表。手間は [`crate::cost::UNICODE_PROPS`] を呼び手が払う）。
pub(crate) fn props(c: char) -> Props {
    let c = c as usize;
    let block = tables::TOP.get(c >> 9).copied().map_or(0, usize::from);
    let block = tables::MIDDLE.get((block << 5) | ((c >> 4) & 31)).copied().map_or(0, usize::from);
    let row = tables::LEAF.get((block << 4) | (c & 15)).copied().map_or(0, usize::from);
    Props { row: tables::ROWS.get(row).copied().unwrap_or([0; 7]) }
}

impl Props {
    /// 種類（General_Category）。
    pub(crate) fn category(self) -> Category {
        CATEGORIES.get(usize::from(self.row[0])).map_or(Category::Cn, |c| c.0)
    }

    /// 正準の結合のクラス（Canonical_Combining_Class。0 は並べ替えない字）。
    pub(crate) fn ccc(self) -> u8 {
        self.row[1]
    }

    /// 文字の種類（Script）。
    pub(crate) fn script(self) -> Script {
        Script(self.row[2])
    }

    /// この字を使う文字の種類（Script_Extensions）を、名前の順に。載っていない字は [`Props::script`] の 1 つだけ。多くて
    /// [`MAX_SCRIPTS`] 個で、なめる手間は属性を引く手間に入っていない。
    pub(crate) fn scripts(self) -> impl Iterator<Item = Script> + Clone {
        let k = usize::from(self.row[3]);
        let own = if k == 0 { Some(self.script()) } else { None };
        let listed = k.checked_sub(1).and_then(|k| {
            let (from, to) = (tables::SCRIPT_SET_AT.get(k)?, tables::SCRIPT_SET_AT.get(k.checked_add(1)?)?);
            tables::SCRIPT_SETS.get(usize::from(*from)..usize::from(*to))
        });
        own.into_iter().chain(listed.unwrap_or(&[]).iter().map(|&s| Script(s)))
    }

    /// 字のまとまりの区切りの属性。
    pub(crate) fn grapheme_break(self) -> Break {
        BREAKS.get(usize::from(self.row[4])).copied().unwrap_or(Break::Other)
    }

    /// インド系の子音のつながりの属性。
    pub(crate) fn conjunct(self) -> Conjunct {
        CONJUNCTS.get(usize::from(self.row[5])).copied().unwrap_or(Conjunct::None)
    }

    fn flag(self, bit: u8) -> bool {
        self.row[6] & bit != 0
    }

    /// 見えない字（Default_Ignorable_Code_Point。ZWJ・異体字セレクタなど）か。
    pub(crate) fn ignorable(self) -> bool {
        self.flag(IGNORABLE)
    }

    /// 双方向の並べ替えが要る字か：Bidi_Class が R・AL・AN・RLE・RLO・RLI。左から右の段落は、このどれもなければ、どの字の段も
    /// 偶数のままで、書いた順に並ぶ（UAX #9。FSI は中に R・AL があるときだけ右から左になる）。AN だけでも、間の空白や記号が右から左に
    /// なって順が入れ替わりうるので入れる。M6 までは、この字のある文字を断る印に使う。
    pub(crate) fn rtl(self) -> bool {
        self.flag(RTL)
    }

    /// 絵文字になりうる字（Extended_Pictographic）か。
    pub(crate) fn pictographic(self) -> bool {
        self.flag(PICTOGRAPHIC)
    }

    /// 正準の分解を持つか（ハングルの音節を除く。それは計算で分ける）。
    fn decomposes(self) -> bool {
        self.flag(DECOMPOSES)
    }
}

/// 字 1 つの属性の全部を、決まった順のバイトで渡す（表と元のデータを照らす口。`gen-unicode --check` と試験が使う）：種類の名前・
/// 結合のクラス・文字の種類の名前・Script_Extensions の名前の並び・区切り・子音のつながり・旗（見えない・右から左・絵文字）・
/// 1 段の分解・大文字（言語なし・トルコ語）・小文字・語頭の大文字（言語なし）。並びの前には数、符号位置は大きい桁が先の 4 バイト。
pub(crate) fn describe(c: char, out: &mut dyn FnMut(&[u8])) {
    let p = props(c);
    out(CATEGORIES.get(p.category() as usize).map_or(b"??", |x| &x.1));
    out(&[p.ccc()]);
    out(&p.script().tag());
    out(&[p.scripts().fold(0u8, |n, _| n.saturating_add(1))]);
    for s in p.scripts() {
        out(&s.tag());
    }
    out(&[p.grapheme_break() as u8, p.conjunct() as u8]);
    out(&[u8::from(p.ignorable()), u8::from(p.rtl()), u8::from(p.pictographic())]);
    let mut chars = |s: &[char]| {
        out(&[u8::try_from(s.len()).unwrap_or(u8::MAX)]);
        for &c in s {
            out(&u32::from(c).to_be_bytes());
        }
    };
    match norm::decompose_step(c) {
        None => chars(&[]),
        Some((a, None)) => chars(&[a]),
        Some((a, Some(b))) => chars(&[a, b]),
    }
    chars(case::upper(c, case::CaseLang::Root).as_slice());
    chars(case::upper(c, case::CaseLang::Turkic).as_slice());
    chars(case::lower(c, case::CaseLang::Root).as_slice());
    chars(case::title(c, case::CaseLang::Root).as_slice());
}

/// 符号位置を 21 ビットずつ詰めた行（小さい順）の並びから、下の `shift` ビットを除いた上の部分（鍵）が `key` に
/// 当たる行を引く。
fn find_packed(rows: &[u64], key: u64, shift: u32) -> Option<u64> {
    let top = |r: u64| r.checked_shr(shift).unwrap_or(0);
    let at = lower_bound(rows, |&r| top(r) < key);
    rows.get(at).copied().filter(|&r| top(r) == key)
}

/// 詰めた行の、下から `k` 番目の符号位置（0 は「ない」）。
fn unpack(row: u64, k: u32) -> Option<char> {
    let v = row.checked_shr(k.saturating_mul(21)).unwrap_or(0) & 0x1f_ffff;
    u32::try_from(v).ok().filter(|&v| v != 0).and_then(char::from_u32)
}

#[cfg(test)]
mod tests;
