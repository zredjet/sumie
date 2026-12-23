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

/// 見えない字（[`invisible`]）の旗。H が字から付け、O が照合・記号の相手・詰めで、K が対のカーニングで飛ばし、H が組んだあとの送りを 0 にして、
/// 字形も描かない。GSUB が置き換えた字形からは外れ（`ot::gdef::reclassed`）、`morx` が置き換えた字形には残る。
#[allow(dead_code, reason = "H が付け、O が見る")]
pub(crate) const IGNORABLE: u16 = 1;

/// 見えない字のうち、つながない印（ZWNJ）・つなぐ印（ZWJ）・ほかの字に効いて飛ばしてはいけないもの（モンゴル文字の異体字の印・
/// タグの字・記号の並べ替えを止めている CGJ（U+034F）：すぐ前の字の結合のクラスが、すぐ後ろの字の 0 でないクラスより大きいもの。ほかの
/// CGJ は飛ばしてよい。`hb-shape` 15.2.0 の動き。分解と並べ替えをしたあとの並びで、並べ替えに使うのと同じクラスで比べる：本家のクラスは、タイ・
/// テルグ・チベット・ヘブライ・アラビアの記号で Unicode のものと違う）。H が [`IGNORABLE`] に重ねて付け、O が、GSUB の照合と、
/// GPOS で記号の相手を探すとき（ZWJ だけ）に、飛ばすかを決めるのに見る。AAT（K）は見ない。
#[allow(dead_code, reason = "H が付け、O が見る")]
pub(crate) const ZWNJ: u16 = 2;
#[allow(dead_code, reason = "H が付け、O が見る")]
pub(crate) const ZWJ: u16 = 4;
#[allow(dead_code, reason = "H が付け、O が見る")]
pub(crate) const HIDDEN: u16 = 8;

/// 合字の部分への結び（O が付ける。AAT では、`morx` が消した字形の、消える前の番号を `no` に置く。ほかは 0 のまま）。合字にまとめたあとも、間にあった結合の記号がどの部分に付くかを覚える。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Lig {
    /// 合字の番号（0 は合字に関わらない）
    pub(crate) no: u16,
    /// 結合の記号が付く部分（1 から。0 はどの部分でもない）。1 → 多で書いた字形では、その中の順（0 から）
    pub(crate) part: u8,
    /// 合字そのものなら、部分の数（合字でなければ 0）
    pub(crate) parts: u8,
}

impl Plain for Lig {}

/// 組んでいる途中の字形 1 つ。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Glyph {
    pub(crate) id: GlyphId,
    /// [`IGNORABLE`] など（O・K・H が足す）
    pub(crate) flags: u16,
    /// もとの字（区切りの中の符号位置の番号。合字は、まとめた字形のうちいちばん小さいもの）
    pub(crate) cluster: u32,
    /// 字形を作った字（まとまりをまとめても変わらない。合字は 1 つ目の字形のもの）。字の範囲に当てる feature の値を引く鍵
    pub(crate) source: u32,
    pub(crate) lig: Lig,
}

impl Plain for Glyph {}

impl Glyph {
    /// `source` 番目の字の字形（まとまりの始めが違うときは、`cluster` を書き換える）。
    pub(crate) const fn new(id: GlyphId, source: u32) -> Glyph {
        Glyph { id, flags: 0, cluster: source, source, lig: Lig { no: 0, part: 0, parts: 0 } }
    }
}

/// 見えない字か：Default_Ignorable の字から、HarfBuzz が幅を残す 8 字（ハングルの埋め草 U+115F・1160・3164・FFA0 と、速記の制御の字
/// U+1BCA0〜1BCA3）を除いたもの。[`IGNORABLE`] の旗を付けるのは、この字だけ。
#[allow(dead_code, reason = "H が使う")]
pub(crate) fn invisible(c: char) -> bool {
    let kept = matches!(u32::from(c), 0x115f | 0x1160 | 0x3164 | 0xffa0 | 0x1bca0..=0x1bca3);
    !kept && crate::unicode::props(c).ignorable()
}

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

    pub(crate) fn behind_mut(&mut self, k: usize) -> Option<&mut Glyph> {
        let at = self.output.len().checked_sub(k)?.checked_sub(1)?;
        self.output.get_mut(at)
    }

    /// 次の `n` 個（残りより多ければ残りの全部）を、そのまま書く側へ写す。
    pub(crate) fn keep(&mut self, n: usize) -> Result<(), Error> {
        let n = n.min(self.rest());
        let to = self.at.saturating_add(n);
        self.output.append_slice(self.input.as_slice().get(self.at..to).unwrap_or(&[]))?;
        self.at = to;
        Ok(())
    }

    /// 次の `n` 個（1 以上）を `with` に置き換えて書く。もとの字はいちばん小さいもの（同じ字に当たる前後の字形まで広げるなら、先に
    /// [`GlyphBuffer::merge`]）。旗は 1 つ目のものから [`IGNORABLE`] を除いたもの：書体が置き換えて選んだ字形は、見えない字として扱わない（O は
    /// HarfBuzz の出力と照らして確かめた。`morx` では旗が残るので、K は [`GlyphBuffer::ahead_mut`] で番号だけを書き換える）。字形を
    /// 作った字は 1 つ目のもの、合字の結びは消える。`with` が空なら消す。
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
        let (flags, source, mut cluster) = (first.flags & !IGNORABLE, first.source, first.cluster);
        let mut rest = used;
        while !rest.is_empty() {
            let (part, next) = rest.split_at_checked(chunk_len(1)).unwrap_or((rest, &[]));
            self.input.budget().spend(part.len() as u64)?;
            // 手間：上で塊ごとに払った
            for g in part {
                cluster = cluster.min(g.cluster);
            }
            rest = next;
        }
        // 手間：`push` が 1 つずつ
        for &id in with {
            self.output.push(Glyph { flags, cluster, ..Glyph::new(id, source) })?;
        }
        self.at = to;
        Ok(true)
    }

    /// 次の 1 個を、`make` の作る `n` 個（2 以上）に置き換えて書く。頭打ちの決めは [`GlyphBuffer::replace`] と同じ。
    pub(crate) fn expand(&mut self, n: usize, make: impl Fn(usize) -> Result<Glyph, Error>) -> Result<bool, Error> {
        let total = self.written().saturating_add(self.rest()).saturating_sub(1).saturating_add(n);
        if self.rest() == 0 {
            return Ok(false);
        }
        if self.capped || total > self.limit {
            self.capped = true;
            return Ok(false);
        }
        // 手間：`push` が 1 つずつ
        for k in 0..n {
            self.output.push(make(k)?)?;
        }
        self.at = self.at.saturating_add(1);
        Ok(true)
    }

    /// 次の `n` 個（残りより多ければ残りの全部）を 1 つのまとまりにする：もとの字を、その中のいちばん小さいものにそろえる。端の字形と
    /// 同じ字に当たる前後の字形も、いっしょにそろえる（1 つのまとまりを割らない）。書き換えて見た字形の数を返す：呼び手が歩数から引く
    /// （前後の同じ字の並びが長いと、`n` よりずっと多いことがある）。
    pub(crate) fn merge(&mut self, n: usize) -> Result<u64, Error> {
        let to = self.at.saturating_add(n.min(self.rest()));
        let inner = self.input.as_slice().get(self.at..to).unwrap_or(&[]);
        let (Some(first), Some(last)) = (inner.first().map(|g| g.cluster), inner.last().map(|g| g.cluster)) else {
            return Ok(0);
        };
        let budget = self.input.budget();
        let mut low = first;
        for g in inner {
            budget.spend(1)?;
            low = low.min(g.cluster);
        }
        let mut seen = 0u64;
        // 中と、後ろに続く「最後の字形と同じ字」
        for (k, g) in self.input.as_mut_slice().iter_mut().enumerate().skip(self.at) {
            if k >= to && (g.cluster != last || low == last) {
                break;
            }
            budget.spend(1)?;
            g.cluster = low;
            seen = seen.saturating_add(1);
        }
        // 前に書いた「1 つ目の字形と同じ字」
        if low != first {
            for g in self.output.as_mut_slice().iter_mut().rev() {
                if g.cluster != first {
                    break;
                }
                budget.spend(1)?;
                g.cluster = low;
                seen = seen.saturating_add(1);
            }
        }
        Ok(seen)
    }

    /// 書いたものの後ろに、新しい字形を足す（読む側は動かさない。AAT の挿入。今の字形の後ろなら、先に [`GlyphBuffer::keep`] で
    /// 1 つ写す）。旗・もとの字・字形を作った字は `like` のもの（見えない字のそばに挿した字形も、見えない）、合字の結びはない。頭打ちに
    /// 当たれば、何もせずに偽（[`GlyphBuffer::replace`] と同じ決め）。
    pub(crate) fn add_new(&mut self, with: &[GlyphId], like: Glyph) -> Result<bool, Error> {
        if with.is_empty() {
            return Ok(true);
        }
        let total = self.written().saturating_add(self.rest()).saturating_add(with.len());
        if self.capped || total > self.limit {
            self.capped = true;
            return Ok(false);
        }
        // 手間：`push` が 1 つずつ
        for &id in with {
            self.output.push(Glyph { id, lig: Lig::default(), ..like })?;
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
        next.resize_to(room, Glyph::new(GlyphId(0), 0))?;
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

    /// まだ読んでいない並びを逆順にする（書いたものには触れない。全部を裏返すのは [`GlyphBuffer::rewind`] のあと）。終わりの字形から
    /// 当てる副表と、右から左の並びを見た目の順にするとき。位置の並びも作ってあれば、それも [`reversed`] で裏返す。
    pub(crate) fn reverse(&mut self) -> Result<(), Error> {
        let budget = self.input.budget();
        reversed(self.input.as_mut_slice().get_mut(self.at..).unwrap_or(&mut []), budget)
    }

    /// まだ読んでいない並び（[`GlyphBuffer::rewind`] のあとなら全部）。
    pub(crate) fn glyphs(&self) -> &[Glyph] {
        self.input.as_slice().get(self.at..).unwrap_or(&[])
    }
}

/// 並びを逆順にする。字形の並びは [`GlyphBuffer::reverse`] で、同じ数の位置の並びはこれで裏返す。
#[allow(dead_code, reason = "右から左の並び（M6）で、位置の並びに使う")]
pub(crate) fn reversed<T>(items: &mut [T], budget: &Budget<'_>) -> Result<(), Error> {
    budget.spend(cost::OP_STEP)?;
    let half = items.len() >> 1;
    let (head, rest) = items.split_at_mut_checked(half).unwrap_or((&mut [], &mut []));
    for (a, b) in head.iter_mut().zip(rest.iter_mut().rev()) {
        budget.spend(2)?;
        core::mem::swap(a, b);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
