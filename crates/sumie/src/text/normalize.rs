//! 組む前の正規化：まとまりの字を、選んだ書体が持つ形に合わせて分け、並べ、合わせ、字形の番号にする。
//!
//! まとまりごとに（[`Normalizer::put_cluster`]）：
//!
//! 1. 1 字だけなら、書体が持てばそのまま。持たなければ、持つ所まで 1 段ずつ正準に分解する。2 字以上なら、書体が持つ限り深く分解する
//! 2. 分けた字と結合の記号を正準の順に並べ、書体が持つ合成済みの字に合わせる。それで足りない字があれば、まとまりの全部を合成した形
//!    （NFC）でも試す（書体の選びが、その形で持つ書体も「持つ」とみるため）
//! 3. ハングルの音節だけは別の決まり（[`Normalizer::hangul`]。`hb-shape` 15.2.0 の実測）：音節 1 字にできなければ、途中の形を作らず字母の
//!    まま組む
//! 4. 異体字セレクタは、書体がその組を持てば、組の字形にして消す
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
    /// 異体字の組で、字形が決まっているか
    fixed: bool,
    /// ほかの字と合わせないか
    alone: bool,
    pad: [u8; 3],
}

impl Plain for NormPart {}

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

/// 1 つの書体の正規化。作業の並びを使い回す。
pub(crate) struct Normalizer<'a, 'b> {
    budget: &'b Budget<'b>,
    set: &'a FontSet,
    no: FaceNo,
    face: Option<Face<'a>>,
    parts: MVec<'b, NormPart>,
}

impl<'a, 'b> Normalizer<'a, 'b> {
    pub(crate) fn new(budget: &'b Budget<'b>, set: &'a FontSet) -> Normalizer<'a, 'b> {
        Normalizer { budget, set, no: FaceNo(0), face: None, parts: MVec::new(budget) }
    }

    /// 書体を替える。
    pub(crate) fn use_face(&mut self, no: FaceNo) {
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
        let deep = chars.len() > 1;
        let mut from = 0usize;
        while let [t, rest @ ..] = chars.get(from..).unwrap_or(&[]) {
            self.budget.spend(cost::NORM_CHAR)?;
            let used = self.hangul(*t, rest)?;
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
                    alone: true,
                    pad: [0; 3],
                })?;
                from = from.saturating_add(1);
                continue;
            }
            self.split(*t, deep)?;
        }
        canonical_order(self.budget, self.parts.as_mut_slice(), |p| p.ccc)?;
        self.recompose()?;
        if missing == Missing::Nothing && !self.complete()? {
            self.whole(chars)?;
        }
        self.put_all(cluster, out)
    }

    /// ハングルの音節 1 つ（字母の並び・音節の字・音節の字と終声）を足し、使った字の数を返す（音節でなければ 0）。
    ///
    /// 書体が音節の全部を 1 字で持てば、それにする。でなければ、字母の並びは字母のまま（初声と中声だけを合わせることはしない）。音節の字は、
    /// 字母の全部（終声が続くなら、初声と中声）を書体が持てば字母に分け、持たなければそのまま。
    fn hangul(&mut self, t: CasedChar, rest: &[CasedChar]) -> Result<usize, Error> {
        let second = rest.first().map(|n| n.c);
        let tail = |c: Option<char>| c.filter(|c| matches!(c, '\u{11a8}'..='\u{11c2}'));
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
            _ => return Ok(0),
        };
        let Some((l, v)) = two else { return Ok(0) };
        self.budget.spend(cost::NORM_CHAR.saturating_add(cost::UNICODE_COMPOSE))?;
        // 声点は、送りがあれば（書体にない字の .notdef も）、音節の前に置く
        let tone = used.checked_sub(1).and_then(|k| rest.get(k)).filter(|n| matches!(n.c, '\u{302e}' | '\u{302f}'));
        let mut taken = used;
        if let Some(tone) = tone
            && let Some(face) = self.face
            && face.advance(self.held(tone.c)?.unwrap_or(GlyphId(0))).is_some_and(|w| w != 0)
        {
            self.jamo(tone.c, tone.source)?;
            taken = taken.saturating_add(1);
        }
        let open = compose(l, v);
        let whole = open.and_then(|c| last.map_or(Some(c), |last| compose(c, last)));
        if let Some(c) = whole
            && self.held(c)?.is_some()
        {
            self.jamo(c, t.source)?;
            return Ok(taken);
        }
        // 音節の字なら、中声は同じ字から。終声は、同じ字からか、続きの字
        let syllable = matches!(t.c, '\u{ac00}'..='\u{d7a3}');
        let own = last.filter(|_| used == 1);
        let source = |k: usize| rest.get(k).map_or(t.source, |n| n.source);
        let (second, third) = match (syllable, own) {
            (true, Some(_)) => (t.source, t.source),
            (true, None) => (t.source, source(0)),
            (false, _) => (source(0), source(1)),
        };
        let mut held = !syllable || (self.held(l)?.is_some() && self.held(v)?.is_some());
        if let Some(last) = own {
            held = held && self.held(last)?.is_some();
        }
        if held {
            self.jamo(l, t.source)?;
            self.jamo(v, second)?;
        } else if let (Some(open), Some(last)) = (open, own)
            && self.held(open)?.is_some()
            && self.held(last)?.is_some()
        {
            // 終声つきの音節の字は、「終声のない音節」と終声に分けてもよい
            self.jamo(open, t.source)?;
        } else {
            self.jamo(t.c, t.source)?;
            if own.is_some() {
                return Ok(taken);
            }
        }
        if let Some(last) = last {
            self.jamo(last, third)?;
        }
        Ok(taken)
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

    /// 字 1 つを、書体が持つ形に分けて `parts` に足す。`deep` なら持つ限り深く、でなければ持つ所まで浅く。どの形でも持たなければ、
    /// そのまま。
    fn split(&mut self, t: CasedChar, deep: bool) -> Result<(), Error> {
        self.budget.spend(cost::NORM_CHAR.saturating_add(cost::UNICODE_DECOMPOSE))?;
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
        let ccc = props(c).ccc();
        self.parts.push(NormPart { c, source, glyph: GlyphId(0), ccc, fixed: false, alone: false, pad: [0; 3] })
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
                && let Some(c) = compose(s.c, p.c)
                && self.held(c)?.is_some()
            {
                if let Some(slot) = self.parts.get_mut(at) {
                    slot.c = c;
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
                        None => (GlyphId(0), norm_flags::HIDDEN),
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
