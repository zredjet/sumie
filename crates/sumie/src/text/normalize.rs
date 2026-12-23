//! 組む前の正規化：まとまりの字を、選んだ書体が持つ形に合わせて分け、並べ、合わせ、字形の番号にする。
//!
//! まとまりごとに（[`Normalizer::put_cluster`]）：
//!
//! 1. 記号の付かない字は、書体が持てばそのまま。持たなければ、持つ所まで 1 段ずつ正準に分解する。記号の付いた字とその記号は、書体が持つ
//!    限り深く分解する（記号の中に異体字セレクタがあれば、付かない字と同じ）
//! 2. 分けた字と結合の記号を正準の順に並べ、書体が持つ合成済みの字に合わせる。それで足りない字があれば、まとまりの全部を合成した形
//!    （NFC）でも試す（書体の選びが、その形で持つ書体も「持つ」とみるため）
//! 3. OpenType の書体では、2 つの文字の種類だけ別の決まりがある（`hb-shape` 15.2.0 の実測。AAT の書体では、書体の `morx` に任せる）。
//!    ハングルの音節は、1 字にできなければ、途中の形を作らず字母のまま組む（[`Normalizer::hangul`]）。タイ文字の「ำ」（U+0E33）とラオ文字の
//!    U+0EB3 は、上の輪と「า」の 2 つに分け、輪を声調などの記号の前に置く（[`Normalizer::am`]）。タイ文字の記号は、`GSUB` に `thai` の
//!    ない古い書体では、私用領域に置かれた、ずらした形の字形に替える（[`Normalizer::old_thai`]）
//! 4. 異体字セレクタは、書体がその組を持てば、組の字形にして消す。続く記号と合わせた合成済みの字を書体が持てば、その字の、ふつうの字形になる
//! 5. 見えない字（Default_Ignorable）と制御文字は、幅 0 の印を付ける。書体の置き換えの規則（ZWJ など）が見るので、並びには残す
//! 6. 書体が持たない空白とハイフンは、[`super::space`] の代わりで描く印を付ける
//! 7. それでもない字は .notdef。何が足りないかは書体の選びの答え（[`Missing`]）に従う：基の字がなければ、`cmap` を引き直さず全部を
//!    .notdef にする（絵の表を持つ書体は、描けないまとまりでも字形を引けてしまう）

use super::caps::CasedChar;
use super::space::stand_in;
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::font::basic::Face;
use crate::font::cmap::Variant;
use crate::font::fallback::Missing;
use crate::font::set::FontSet;
use crate::font::{FaceNo, GlyphId};
use crate::mem::{MVec, Plain};
use crate::unicode::norm::{MAX_DECOMPOSED, canonical_order, compose, decompose_step, nfc};
use crate::unicode::{Category, props};

/// [`NormChar::flags`] のビット。
pub(crate) mod norm_flags {
    /// 書体にない字（.notdef で描く。報告に載せる）
    pub(crate) const MISSING: u16 = 1 << 0;
    /// 見えない字・制御文字（組んだあと、幅を 0 にして描かない。字形の番号は、書体が持つものか .notdef）
    pub(crate) const HIDDEN: u16 = 1 << 1;
    /// ほかの字の字形を借りた空白かハイフン（幅は [`super::super::space::advance`]）
    pub(crate) const STAND_IN: u16 = 1 << 2;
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
    /// もとの字の番号（合わせた字は、その最初の字）
    pub(crate) source: u32,
    /// まとまりの最初のもとの字の番号
    pub(crate) cluster: u32,
}

impl Plain for NormChar {}

/// 途中の字。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct NormPart {
    c: char,
    source: u32,
    glyph: GlyphId,
    /// 結合のクラス
    ccc: u8,
    /// 異体字の組か、タイ文字の替えで、字形が決まっているか
    fixed: bool,
    /// ほかの字と合わせないか
    alone: bool,
    pad: [u8; 3],
}

impl Plain for NormPart {}

impl NormPart {
    fn new(c: char, source: u32) -> NormPart {
        // タイ文字の下の母音（クラス 103）は、U+0E3A（9）より前に並べる（`hb-shape` 15.2.0 の実測）
        let ccc = match props(c).ccc() {
            103 => 3,
            ccc => ccc,
        };
        NormPart { c, source, glyph: GlyphId(0), ccc, fixed: false, alone: false, pad: [0; 3] }
    }
}

/// 書体が持つかを見る字か（見えない字・制御文字・行と段落の区切りの字は見ない。`font::fallback` と同じ）。
fn counts(c: char) -> bool {
    let p = props(c);
    !p.ignorable() && !matches!(p.category(), Category::Cc | Category::Zl | Category::Zp)
}

/// 見えない字のうち、書体が字形を持てば描くもの（ハングルの字母の埋め草。Chrome と同じ）。
fn is_filler(c: char) -> bool {
    matches!(c, '\u{115f}' | '\u{1160}' | '\u{3164}' | '\u{ffa0}')
}

/// 異体字セレクタ（`cmap` の組を引くもの。モンゴル文字のものは置き換えの規則が見るので、入れない）。
fn is_selector(c: char) -> bool {
    matches!(c, '\u{fe00}'..='\u{fe0f}' | '\u{e0100}'..='\u{e01ef}')
}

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
    parts: MVec<'b, NormPart>,
}

impl<'a, 'b> Normalizer<'a, 'b> {
    pub(crate) fn new(budget: &'b Budget<'b>, set: &'a FontSet) -> Normalizer<'a, 'b> {
        let ways = Ways { aat: false, thai: true };
        Normalizer { budget, set, no: FaceNo(0), face: None, ways, parts: MVec::new(budget) }
    }

    /// 区切りを替える：書体と、その組み方（[`Ways::thai`] は、区切りがタイ文字でなければ `true` にする）。
    pub(crate) fn use_face(&mut self, no: FaceNo, ways: Ways) {
        self.ways = ways;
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

    /// まとまり 1 つ（もとの字の番号の順。空なら何もしない）を、`out` の後ろに足す。`missing` は、書体の選びの答え。
    pub(crate) fn put_cluster(
        &mut self,
        chars: &[CasedChar],
        missing: Missing,
        out: &mut MVec<'_, NormChar>,
    ) -> Result<(), Error> {
        let Some(first) = chars.first() else { return Ok(()) };
        let cluster = first.source;
        if missing == Missing::Base {
            for t in chars {
                self.budget.spend(cost::NORM_CHAR)?;
                let flags = if counts(t.c) { norm_flags::MISSING } else { norm_flags::HIDDEN };
                out.push(NormChar { c: t.c, glyph: GlyphId(0), flags, source: t.source, cluster })?;
            }
            return Ok(());
        }
        self.parts.clear();
        let mut deep = true;
        let mut from = 0usize;
        while let [t, rest @ ..] = chars.get(from..).unwrap_or(&[]) {
            self.budget.spend(cost::NORM_CHAR)?;
            if from == 0 || !props(t.c).category().is_mark() {
                deep = !is_selector(t.c) && self.marked(rest)?;
            }
            let used = if self.ways.aat { 0 } else { self.hangul(*t, rest)? };
            if used > 0 {
                from = from.saturating_add(used);
                continue;
            }
            from = from.saturating_add(1);
            if let Some(s) = rest.first().filter(|s| is_selector(s.c))
                && let Some(glyph) = self.sequence(t.c, s.c)?
            {
                let ccc = props(t.c).ccc();
                self.parts.push(NormPart {
                    c: t.c,
                    source: t.source,
                    glyph,
                    ccc,
                    fixed: true,
                    alone: false,
                    pad: [0; 3],
                })?;
                from = from.saturating_add(1);
                continue;
            }
            if self.ways.aat || !self.am(*t)? {
                self.split(*t, deep)?;
            }
        }
        if self.ways == (Ways { aat: false, thai: false }) {
            self.old_thai()?;
        }
        canonical_order(self.budget, self.parts.as_mut_slice(), |p| p.ccc)?;
        self.recompose()?;
        if missing == Missing::Nothing && !self.complete()? {
            self.whole(chars)?;
        }
        self.put_all(cluster, out)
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
        let taken = used.saturating_add(self.tone(rest, used)?);
        self.jamo(t.c, t.source)?;
        self.jamo(v.c, v.source)?;
        if let Some(last) = last {
            self.jamo(last.c, last.source)?;
        }
        Ok(taken)
    }

    /// `used` 字の音節のすぐ後ろの声点は、送りがあれば（書体にない字の .notdef も）、音節の前に置く。使った字の数を返す。
    fn tone(&mut self, rest: &[CasedChar], used: usize) -> Result<usize, Error> {
        let tone = used.checked_sub(1).and_then(|k| rest.get(k)).filter(|n| matches!(n.c, '\u{302e}' | '\u{302f}'));
        if let Some(tone) = tone
            && let Some(face) = self.face
            && face.advance(self.held(tone.c)?.unwrap_or(GlyphId(0))).is_some_and(|w| w != 0)
        {
            self.jamo(tone.c, tone.source)?;
            return Ok(1);
        }
        Ok(0)
    }

    /// タイ文字の「ำ」とラオ文字の U+0EB3 を、上の輪と「า」の 2 つに分ける。輪は、すぐ前に続く上の記号（母音・声調）の前に置く。書体が
    /// 2 つを持たなければ分けない（`false`）。
    fn am(&mut self, t: CasedChar) -> Result<bool, Error> {
        let (ring, aa) = match t.c {
            '\u{e33}' => ('\u{e4d}', '\u{e32}'),
            '\u{eb3}' => ('\u{ecd}', '\u{eb2}'),
            _ => return Ok(false),
        };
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
        self.parts.insert(at, NormPart::new(ring, t.source))?;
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
        self.parts.push(NormPart::new(c, source))
    }

    /// 書体が持つ合成済みの字に合わせる（正準の合成。並べたあとの `parts` に、前から詰めて書く）。
    fn recompose(&mut self) -> Result<(), Error> {
        let (mut starter, mut last) = (None::<usize>, 0u8);
        let mut to = 0usize;
        for i in 0..self.parts.len() {
            self.budget.spend(cost::NORM_CHAR.saturating_add(cost::UNICODE_COMPOSE))?;
            let Some(&p) = self.parts.get(i) else { break };
            if let Some(at) = starter
                && let Some(&s) = self.parts.get(at)
                && !p.alone
                && !s.alone
                && (to == at.saturating_add(1) || last < p.ccc)
                && props(p.c).category().is_mark()
                && let Some(c) = compose(s.c, p.c)
                && self.held(c)?.is_some()
            {
                if let Some(slot) = self.parts.get_mut(at) {
                    // 異体字の組の字形だった字も、合成済みの字の、ふつうの字形になる
                    (slot.c, slot.fixed) = (c, false);
                }
                continue;
            }
            if p.ccc == 0 {
                starter = Some(to);
            }
            last = p.ccc;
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
            if !p.fixed && counts(p.c) && self.held(p.c)?.is_none() && self.borrowed(p.c)?.is_none() {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// まとまりの全部を合成した形で、書体が全部を持つなら、それに替える。
    fn whole(&mut self, chars: &[CasedChar]) -> Result<(), Error> {
        let Some(first) = chars.first() else { return Ok(()) };
        let mut all: MVec<'b, char> = MVec::new(self.budget);
        nfc(self.budget, chars.iter().map(|t| t.c), &mut all)?;
        for &c in all.as_slice() {
            self.budget.spend(cost::NORM_CHAR)?;
            if counts(c) && self.held(c)?.is_none() {
                return Ok(());
            }
        }
        self.parts.clear();
        for &c in all.as_slice() {
            self.budget.spend(cost::NORM_CHAR)?;
            self.put_part(c, first.source)?;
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
    fn put_all(&self, cluster: u32, out: &mut MVec<'_, NormChar>) -> Result<(), Error> {
        for p in self.parts.as_slice() {
            self.budget.spend(cost::NORM_CHAR)?;
            let (glyph, flags) = if p.fixed {
                (p.glyph, 0)
            } else {
                let own = self.held(p.c)?;
                match own {
                    Some(g) if counts(p.c) || is_filler(p.c) => (g, 0),
                    _ if !counts(p.c) && !matches!(p.c, '\u{2028}' | '\u{2029}') => {
                        (own.unwrap_or(GlyphId(0)), norm_flags::HIDDEN)
                    }
                    _ => match self.borrowed(p.c)? {
                        Some(g) => (g, norm_flags::STAND_IN),
                        None if counts(p.c) => (GlyphId(0), norm_flags::MISSING),
                        None => (own.unwrap_or(GlyphId(0)), norm_flags::HIDDEN),
                    },
                }
            };
            out.push(NormChar { c: p.c, glyph, flags, source: p.source, cluster })?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
