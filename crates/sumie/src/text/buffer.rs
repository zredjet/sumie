//! 字形の並び。読む側と書く側の 2 本を持つ：前から読み、置き換えた字形を書く側に積む。1 本の途中に差し込むと、1 → 多の
//! 置き換えのたびに後ろをずらして 2 乗の写しになる。
//!
//! 使い方：H が字から [`GlyphBuffer::push`] で並べ、O・K が lookup（副表）ごとに前から [`GlyphBuffer::keep`]・
//! [`GlyphBuffer::replace`] で進み、終わりに [`GlyphBuffer::rewind`] で書く側を次の読む側にする（写さずに入れ替える）。文脈の lookup の
//! 中の置き換えは、[`GlyphBuffer::back`] で戻って当てる。長さの変わらない書き換え（AAT の状態機械など）は [`GlyphBuffer::ahead_mut`]。

use crate::budget::{Budget, chunk_len};
use crate::cost;
use crate::error::Error;
use crate::font::GlyphId;
use crate::mem::{MVec, Plain};

/// 見えない字（Default_Ignorable）の旗。H が字から付け、O が文脈の照合で飛ばし、H が組んだあとの送りを 0 にする。置き換えた字形
/// からは外れる（[`GlyphBuffer::replace`]）。
#[allow(dead_code, reason = "H が付け、O が見る")]
pub(crate) const IGNORABLE: u16 = 1;

/// 組んでいる途中の字形 1 つ。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Glyph {
    pub(crate) id: GlyphId,
    /// [`IGNORABLE`] など（O・K・H が足す）
    pub(crate) flags: u16,
    /// もとの字（区切りの中の符号位置の番号。合字は、まとめた字形のうちいちばん小さいもの）
    pub(crate) cluster: u32,
}

impl Plain for Glyph {}

/// 字形の位置（書体の単位）。並びが決まってから、字形と同じ数を作る（GPOS・`kerx`・`kern` は数を変えない。O・K が書き、L が読む）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[allow(dead_code, reason = "O・K が書き、L が読む")]
pub(crate) struct GlyphPos {
    pub(crate) x_advance: i32,
    pub(crate) y_advance: i32,
    pub(crate) x_offset: i32,
    pub(crate) y_offset: i32,
}

impl Plain for GlyphPos {}

/// 字形の並び。
pub(crate) struct GlyphBuffer<'b> {
    /// 読む側。`at` より前はもう読んだ（戻すときの置き場にする）
    input: MVec<'b, Glyph>,
    at: usize,
    /// 書く側
    output: MVec<'b, Glyph>,
    /// 字形の数（まだ読んでいないものと書いたものの和）の頭打ち
    limit: usize,
    /// 頭打ちに当たったか
    capped: bool,
}

#[allow(dead_code, reason = "H が作り、O・K が置き換える")]
impl<'b> GlyphBuffer<'b> {
    /// 空の並び。`limit` は字形の数の頭打ち（[`super::steps::glyph_limit`]）。
    pub(crate) fn new(budget: &'b Budget<'b>, limit: usize) -> GlyphBuffer<'b> {
        GlyphBuffer { input: MVec::new(budget), at: 0, output: MVec::new(budget), limit, capped: false }
    }

    /// 読む側の終わりに 1 つ足す（組み始める前に並べる）。
    pub(crate) fn push(&mut self, g: Glyph) -> Result<(), Error> {
        self.input.push(g)
    }

    /// まだ読んでいない数。
    pub(crate) fn rest(&self) -> usize {
        self.input.len().saturating_sub(self.at)
    }

    /// 書いた数。
    pub(crate) fn written(&self) -> usize {
        self.output.len()
    }

    /// 次に読むものから `k` 個先の字形（0 は次に読むもの）。
    pub(crate) fn ahead(&self, k: usize) -> Option<&Glyph> {
        self.input.get(self.at.checked_add(k)?)
    }

    pub(crate) fn ahead_mut(&mut self, k: usize) -> Option<&mut Glyph> {
        self.input.get_mut(self.at.checked_add(k)?)
    }

    /// 書いたもののうち、後ろから `k` 個目（0 は最後に書いたもの）。
    pub(crate) fn behind(&self, k: usize) -> Option<&Glyph> {
        self.output.get(self.output.len().checked_sub(k)?.checked_sub(1)?)
    }

    /// 次の `n` 個（残りより多ければ残りの全部）を、そのまま書く側へ写す。
    pub(crate) fn keep(&mut self, n: usize) -> Result<(), Error> {
        let n = n.min(self.rest());
        let to = self.at.saturating_add(n);
        self.output.append_slice(self.input.as_slice().get(self.at..to).unwrap_or(&[]))?;
        self.at = to;
        Ok(())
    }

    /// 次の `n` 個（1 以上）を `with` に置き換えて書く。もとの字はいちばん小さいもの（同じ字に当たる前後の字形まで広げるのは
    /// O・K）。旗は 1 つ目のものから [`IGNORABLE`] を除いたもの：書体が置き換えて選んだ字形は、見えない字として扱わない（O・K・H
    /// が harfrust の出力と照らして確かめる。AAT で旗を残す決めになれば、K が [`GlyphBuffer::ahead_mut`] で番号だけを書き換える）。`with` が空なら消す。
    ///
    /// 残りが足りないか、字形を増やす置き換えが頭打ちに当たれば、何もせずに偽（後ろの方は [`GlyphBuffer::capped`] で見分ける）。
    /// 1 度当たったら、あとで減っても増やす置き換えはしない（歩数を使い切ったときと同じく、そこで終わり）。
    pub(crate) fn replace(&mut self, n: usize, with: &[GlyphId]) -> Result<bool, Error> {
        let to = self.at.saturating_add(n);
        let Some(used) = self.input.as_slice().get(self.at..to) else { return Ok(false) };
        let Some(first) = used.first() else { return Ok(false) };
        let total = self.written().saturating_add(self.rest()).saturating_sub(n).saturating_add(with.len());
        if with.len() > n && (self.capped || total > self.limit) {
            self.capped = true;
            return Ok(false);
        }
        let (flags, mut cluster) = (first.flags & !IGNORABLE, first.cluster);
        let mut rest = used;
        while !rest.is_empty() {
            let (part, next) = rest.split_at_checked(chunk_len(1)).unwrap_or((rest, &[]));
            self.input.budget().spend(part.len() as u64)?;
            for g in part {
                cluster = cluster.min(g.cluster);
            }
            rest = next;
        }
        for &id in with {
            self.output.push(Glyph { id, flags, cluster })?;
        }
        self.at = to;
        Ok(true)
    }

    /// 書いたものの後ろに、新しい字形を足す（読む側は動かさない。AAT の挿入。今の字形の後ろなら、先に [`GlyphBuffer::keep`] で
    /// 1 つ写す）。もとの字は `cluster`、旗は立てない。頭打ちに当たれば、何もせずに偽（[`GlyphBuffer::replace`] と同じ決め）。
    pub(crate) fn add_new(&mut self, with: &[GlyphId], cluster: u32) -> Result<bool, Error> {
        if with.is_empty() {
            return Ok(true);
        }
        let total = self.written().saturating_add(self.rest()).saturating_add(with.len());
        if self.capped || total > self.limit {
            self.capped = true;
            return Ok(false);
        }
        for &id in with {
            self.output.push(Glyph { id, flags: 0, cluster })?;
        }
        Ok(true)
    }

    /// 字形の数の頭打ちに当たったか（増やす置き換えを断ったことがある。O・K はそれ以上当てはめず、H が見て T が警告を載せる）。
    pub(crate) fn capped(&self) -> bool {
        self.capped
    }

    /// 書いたもののうち後ろの `n` 個（書いた数より多ければ全部）を、読む側へ戻す。
    pub(crate) fn back(&mut self, n: usize) -> Result<(), Error> {
        let n = n.min(self.output.len());
        if n > self.at {
            self.make_room(n)?;
        }
        let (from, to) = (self.output.len().saturating_sub(n), self.at.saturating_sub(n));
        self.input.budget().spend(cost::OP_STEP)?;
        for k in 0..n {
            self.input.budget().spend(1)?;
            if let (Some(&g), Some(slot)) =
                (self.output.get(from.saturating_add(k)), self.input.get_mut(to.saturating_add(k)))
            {
                *slot = g;
            }
        }
        self.output.truncate(from);
        self.at = to;
        Ok(())
    }

    /// 読む側の前に、少なくとも `n` 個の置き場を作る（1 → 多で書いた数が読んだ数を超えたあとに戻るとき）。残りの数と同じだけは
    /// 空けるので、くり返しても写しの合計は 2 乗にならない。
    fn make_room(&mut self, n: usize) -> Result<(), Error> {
        let rest = self.rest();
        let room = n.max(rest);
        let mut next = MVec::with_capacity(self.input.budget(), room.saturating_add(rest))?;
        next.resize_to(room, Glyph { id: GlyphId(0), flags: 0, cluster: 0 })?;
        next.append_slice(self.input.as_slice().get(self.at..).unwrap_or(&[]))?;
        self.input = next;
        self.at = room;
        Ok(())
    }

    /// 残りを写して、書いた並びを次の読む側にする（次の lookup・副表のために頭へ戻る）。
    pub(crate) fn rewind(&mut self) -> Result<(), Error> {
        self.keep(self.rest())?;
        core::mem::swap(&mut self.input, &mut self.output);
        self.output.clear();
        self.at = 0;
        Ok(())
    }

    /// まだ読んでいない並び（[`GlyphBuffer::rewind`] のあとなら全部）。
    pub(crate) fn glyphs(&self) -> &[Glyph] {
        self.input.as_slice().get(self.at..).unwrap_or(&[])
    }
}

#[cfg(test)]
mod tests;
