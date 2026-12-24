//! GPOS：字形の位置（OpenType の「GPOS」の章）。型 1〜6 をここで当て、7・8 は [`super::context`]、9 は表の読みが開く。横書きだけ（縦書きは
//! M6 の単位 V1）。
//!
//! 順は [`Placing::place`]（計画の lookup を全部）→ [`Placing::kern`]（GPOS に `kern` がないとき）→ [`drop_marks`]（結合の
//! 記号の送りを 0 に。するかは H が決める）→ [`Placing::drop_hidden`]（見えない字）→ [`Placing::finish`]（つなぎと記号の位置を、相手の
//! 位置に足し込む）。記号の横の位置は「相手の原点からのずれ」で覚え、間の送りは最後に
//! 引く：あとの lookup か 2 段目で送りが変わっても、記号は相手からずれない。縦の位置は、付けた時点の相手の位置で決める：あとの lookup で
//! 相手が上下しても、記号は動かない（本家の HarfBuzz 15.2.0 と Chrome 159 を動かした結果。harfrust は記号も動かす）。
//!
//! 右から左では、[`Placing::place`] までをもとの字の順で当て、[`Placing::pause`] で結びを取り出し、呼び手が字形と位置を裏返してから
//! [`Placing::resume`] で続ける：`kern` と、送りを 0 にする段と、結びを足し込む段は、見える順（左から右）の並びを見る（`hb-shape` 15.2.0）。向きで
//! 式が変わるのは、筆記体のつなぎの横だけ（[`Placing::cursive`]）。
//!
//! 数は書体の単位の整数。ヒンティングの表（Device）は見ず、可変の差分（VariationIndex）だけを足す。

use super::Layout;
use super::context::{Cx, Fixed, Leaf, Stop, Target, View, Way, covered, settled};
use super::gdef::{COMBINING, MARK, MULTIPLIED, SKIP_MARKS, SPACING};
use super::plan::{FeatureRange, Plan, Side};
use super::table::{IGNORE_MARKS, LookupProps, RIGHT_TO_LEFT, find16, glyph_class, sub};
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::font::bytes::{Records, i16_at, offset16_at, tail, u16_at};
use crate::font::varstore::round_delta;
use crate::mem::{MVec, Plain};
use crate::text::buffer::{Glyph, GlyphPos, IGNORABLE, WIDE, ZWJ, reversed};
use crate::text::steps::Steps;

/// 値の記録の形のうち、意味のある桁。
const VALUE_FORMAT: u16 = 0xff;

/// ほかの字形への結び。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Link {
    /// 相手の番号 ＋ 1（0 は結びなし）
    to: u32,
    /// 結合の記号の結び（真）か、筆記体のつなぎ（偽）か
    mark: bool,
}

impl Plain for Link {}

/// 並びを裏返す間の、結び（[`Placing::pause`]）。
pub(crate) struct Links<'b> {
    links: MVec<'b, Link>,
    linked: bool,
}

impl Links<'_> {
    /// 字形の並びを裏返すのに合わせて、結びも裏返す（相手の番号も写し替える）。
    pub(crate) fn reverse(&mut self, budget: &Budget<'_>) -> Result<(), Error> {
        let after = short(self.links.len()).saturating_add(1);
        for l in self.links.as_mut_slice() {
            budget.spend(1)?;
            if l.to != 0 {
                l.to = after.saturating_sub(l.to);
            }
        }
        reversed(self.links.as_mut_slice(), budget)
    }
}

/// どの字形を、送りを 0 にする記号とみるか（文字の種類ごとに H が決める。`hb-shape` 15.2.0 の動き：ラテン・ギリシャ・漢字などは両方、ハングルは
/// `by_char` だけ、デーヴァナーガリー・クメールなどはどちらもしない、タイ・ラオ・チベット・ミャンマー・シンハラ・ジャワなどは `by_class` だけ）。
/// `by_class` だけの種類のうち、タイとラオのほかは、[`Placing::place`] の前に 0 にする（GPOS が足した送りは残る）。
///
/// 書体の GSUB で選ばれた文字の種類の名前にも依る（GSUB がなければ上のとおり）：`DFLT`・`latn`（ミャンマーでは `mymr` も）が選ばれたら、
/// タイ・ラオ・ハングル・クメールのほかは、ラテンと同じ。`dev3`・`bng3` など、インドの文字の 3 つ目の名前なら、`by_class` だけで `place` の前。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MarkWidths {
    /// GDEF の分類が記号の字形
    pub(crate) by_class: bool,
    /// 位置を決める表のない書体で、もとの字が結合の記号（Mn）の字形（GDEF がふつうの字に分類していても）。並びの始めに続くもの（重ねる字が
    /// ない）と、もとが見えない字（置き換えて見えるもの。`hb-shape` 15.2.0・Chrome 159）・結合のクラスが 0 の字（`hb-shape` 15.2.0。基の字形の箱が
    /// 読めないときだけは 0。`shape::place`）は除く
    pub(crate) by_char: bool,
}

/// 区切りの向きと、並びの順。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Order {
    /// 左から右（もとの字の順）
    Forward,
    /// 右から左の区切りの、もとの字の順
    Backward,
    /// 右から左の区切りの、裏返した順（見える順）
    Turned,
}

impl Order {
    /// 右から左に組む（`rtl`）区切りの、裏返す前（`turned` が偽）か、あとか。
    pub(crate) fn of(rtl: bool, turned: bool) -> Order {
        match (rtl, turned) {
            (false, _) => Order::Forward,
            (true, false) => Order::Backward,
            (true, true) => Order::Turned,
        }
    }
}

/// 結合の記号の送りを 0 にする。どれを記号とみるかは、文字の種類で違う（[`MarkWidths`]）。`pull`（位置を決める表のない書体。
/// `!`[`Layout::places_marks`]）なら、0 にした分だけ左へずらす：送りの中に描いてある記号を、前の字に重ねる。右から左に組む区切りでは、
/// ずらさない（記号が前の字の左に来るので。`hb-shape` 15.2.0）。GDEF の記号は、並びの始めのものも 0 に
/// する（HarfBuzz を動かした結果と同じ）。ふつうは [`Placing::kern`] のあとに、文字の種類によっては [`Placing::place`] の前に呼ぶ。AAT の位置の
/// 決め方でも使う。0 にした字形の番号を `dropped` に渡す。
pub(crate) fn drop_marks(
    budget: &Budget<'_>,
    glyphs: &[Glyph],
    pos: &mut [GlyphPos],
    widths: MarkWidths,
    pull: bool,
    order: Order,
    mut dropped: impl FnMut(usize),
) -> Result<(), Error> {
    // もとの字の順で前に、結合の記号（Mn・Mc・Me）でない字形があったか
    let mut based = false;
    for n in 0..glyphs.len() {
        budget.spend(1)?;
        let k = if order == Order::Turned { glyphs.len().saturating_sub(n).saturating_sub(1) } else { n };
        let (Some(g), Some(p)) = (glyphs.get(k), pos.get_mut(k)) else { continue };
        let combining = g.flags & (COMBINING | WIDE) == COMBINING;
        based |= g.flags & (COMBINING | SPACING) == 0;
        if (widths.by_class && g.flags & MARK != 0) || (widths.by_char && pull && combining && based) {
            if pull && order == Order::Forward {
                p.x_offset = p.x_offset.saturating_sub(p.x_advance);
            }
            (p.x_advance, p.y_advance) = (0, 0);
            dropped(k);
        }
    }
    Ok(())
}

/// [`Placing::drop_hidden`] の中身。
pub(crate) fn drop_ignored(budget: &Budget<'_>, glyphs: &[Glyph], pos: &mut [GlyphPos]) -> Result<(), Error> {
    for (g, p) in glyphs.iter().zip(pos) {
        budget.spend(1)?;
        if g.flags & IGNORABLE != 0 {
            (p.x_advance, p.y_advance, p.x_offset) = (0, 0, 0);
        }
    }
    Ok(())
}

/// 位置を決めている途中のもの。
pub(crate) struct Placing<'g, 'b> {
    glyphs: &'g [Glyph],
    pos: &'g mut [GlyphPos],
    at: usize,
    links: MVec<'b, Link>,
    /// 結びを足し込むことが要るか（結びを作ったか、並びと交わる向きに動かしたか）
    linked: bool,
    /// 右から左に組むか（[`Placing::place`] の間、並びはもとの字の順のまま）
    rtl: bool,
    /// 今の lookup で最後に見つけた、記号の付く相手の番号と、探し終えた位置（記号ごとに頭までさかのぼると、記号の長い並びで 2 乗に
    /// なる）
    base: Option<usize>,
    searched: usize,
    /// 結びをたどる途中の置き場
    path: MVec<'b, u32>,
}

impl<'g, 'b> Placing<'g, 'b> {
    /// `pos` は `glyphs` と同じ数で、送りがもう入っている。
    pub(crate) fn new(
        budget: &'b Budget<'b>,
        glyphs: &'g [Glyph],
        pos: &'g mut [GlyphPos],
        rtl: bool,
    ) -> Result<Placing<'g, 'b>, Error> {
        let mut links = MVec::new(budget);
        links.resize_to(glyphs.len(), Link::default())?;
        Ok(Placing::resume(budget, glyphs, pos, rtl, Links { links, linked: false }))
    }

    /// 結びを取り出して、いったん終える（並びを裏返す間）。
    pub(crate) fn pause(self) -> Links<'b> {
        Links { links: self.links, linked: self.linked }
    }

    /// [`Placing::pause`] の続き。`links` は、並びと一緒に裏返したもの。
    pub(crate) fn resume(
        budget: &'b Budget<'b>,
        glyphs: &'g [Glyph],
        pos: &'g mut [GlyphPos],
        rtl: bool,
        Links { links, linked }: Links<'b>,
    ) -> Placing<'g, 'b> {
        Placing { glyphs, pos, at: 0, links, linked, rtl, base: None, searched: 0, path: MVec::new(budget) }
    }

    /// 計画の GPOS の lookup を全部当てる。歩数の頭打ちに当たれば、そこまでの位置で終わる。
    pub(crate) fn place(
        &mut self,
        budget: &'b Budget<'b>,
        steps: &mut Steps,
        layout: &Layout<'_>,
        plan: &Plan<'b>,
        ranges: &[FeatureRange],
    ) -> Result<(), Error> {
        let Some(table) = layout.side_table(Side::Gpos) else { return Ok(()) };
        for &now in plan.lookups(Side::Gpos) {
            // GSUB と同じく、当てるものがなくても払う
            budget.spend(cost::SHAPE_STEP)?;
            let Some(lookup) = table.lookup(now.index, Side::Gpos.extension()) else { continue };
            let mut cx = Cx::new(budget, steps, (layout.gdef, table), (plan, Side::Gpos), ranges, now);
            (self.at, self.base, self.searched) = (0, None, 0);
            let mut pass = || -> Result<(), Stop> {
                // 手間：`candidate` が、見る字形 1 つに 1 歩から
                while let Some(k) = cx.candidate(self.glyphs.get(self.at..).unwrap_or(&[]), &lookup)? {
                    self.at = self.at.saturating_add(k);
                    if !cx.apply(self, now.index, &lookup)? {
                        self.at = self.at.saturating_add(1);
                    }
                }
                Ok(())
            };
            settled(pass())?;
            if steps.exhausted() {
                break;
            }
        }
        Ok(())
    }

    /// `kern` 表を当てる（GPOS のあと。この区切りで当てた GPOS に `kern` がないとき、H が呼ぶ）。計画が頭打ちを超えていれば当てない（GPOS に `kern` が
    /// あるかを見終えていない）。並びと交わる向きの副表は、この区切りで GPOS を当てた（`gpos`）なら当てない（ADR-235 (4)）。書体の GPOS を
    /// 当てない区切り（`hebr` の組のない書体のヘブライ文字など）は、[`Placing::place`] を呼ばずに、`gpos` を偽にする。そういう区切りでは、
    /// 書体の GPOS に `kern` があっても呼ぶ。
    pub(crate) fn kern(
        &mut self,
        budget: &Budget<'_>,
        steps: &mut Steps,
        layout: &Layout<'_>,
        plan: &Plan<'_>,
        ranges: &[FeatureRange],
        gpos: bool,
    ) -> Result<(), Error> {
        if plan.complex() {
            return Ok(());
        }
        let links = &mut self.links;
        let cross = !(gpos && layout.has(Side::Gpos));
        let moved = super::kern::apply(budget, steps, layout, (plan, ranges), cross, self.glyphs, self.pos, || {
            // 交わる向きに動かすのは GPOS を当てないときだけなので、ほかの結びはない
            for (k, l) in links.as_mut_slice().iter_mut().enumerate() {
                budget.spend(1)?;
                *l = Link { to: short(k), mark: false };
            }
            Ok(())
        })?;
        self.linked |= moved;
        Ok(())
    }

    /// [`drop_marks`] だけを呼ぶ（組み手だけの照らしの口が使う。組む本体は、0 にした字形の `trak` も落とすので、直に呼ぶ）。
    pub(crate) fn drop_mark_advances(
        &mut self,
        budget: &Budget<'_>,
        widths: MarkWidths,
        pull: bool,
    ) -> Result<(), Error> {
        let order = Order::of(self.rtl, self.rtl);
        drop_marks(budget, self.glyphs, self.pos, widths, pull, order, |_| {})
    }

    /// 見えない字（[`IGNORABLE`]。置き換えた字形は除く）の送りと横のずれを 0 にする。[`Placing::finish`] の前に呼ぶ：あとで 0 に
    /// すると、その送りの向こうの記号がずれる。縦のずれは残す（つながった字形が見る。HarfBuzz を動かした結果と同じ）。
    pub(crate) fn drop_hidden(&mut self, budget: &Budget<'_>) -> Result<(), Error> {
        drop_ignored(budget, self.glyphs, self.pos)
    }

    /// 今の字形と位置（送りを変える段が、`kern` と [`Placing::finish`] の間で使う）。
    pub(crate) fn parts(&mut self) -> (&'g [Glyph], &mut [GlyphPos]) {
        (self.glyphs, self.pos)
    }

    /// 結びを足し込んで終える。どの字形も 1 度だけ、相手の位置が決まってから決める（輪になった結びは、たどり始めた所で切る）。
    ///
    /// 返すのは、字形ごとの、記号の結びの元の字形（たどった先の、記号として結ばれていない字形）の番号。結ばれていなければ自分で、結びが
    /// 1 つもなければ空の並び（送りを書体の単位でない量で変える段が、同じだけ記号を戻すのに使う。`text::aat` の `Links::settle` と同じ）。
    pub(crate) fn finish(mut self, budget: &'b Budget<'b>) -> Result<MVec<'b, u32>, Error> {
        let mut roots: MVec<'b, u32> = MVec::new(budget);
        if !self.linked {
            return Ok(roots);
        }
        // 手間：`push` が 1 つずつ
        for i in 0..self.pos.len() {
            roots.push(short(i))?;
        }
        // 字形の前までの送りの和
        let mut before: MVec<'b, i64> = MVec::with_capacity(budget, self.pos.len())?;
        let mut sum = 0i64;
        // 手間：`push` が 1 つずつ
        for p in self.pos.iter() {
            before.push(sum)?;
            sum = sum.saturating_add(i64::from(p.x_advance));
        }
        for i in 0..self.links.len() {
            budget.spend(1)?;
            // 結びを外しながら相手をたどる（外した字形は、決まったか、今たどっている途中）
            let mut k = i;
            self.path.clear();
            // 手間：`push` が 1 つずつ
            while let Some(link) = self.links.get_mut(k).filter(|l| l.to != 0) {
                self.path.push(short(k))?;
                self.path.push(link.to | if link.mark { MARK_BIT } else { 0 })?;
                k = (link.to as usize).saturating_sub(1);
                *link = Link::default();
            }
            while let (Some(to), Some(from)) = (self.path.pop(), self.path.pop()) {
                budget.spend(1)?;
                self.follow(from as usize, to, before.as_slice());
                if to & MARK_BIT != 0 {
                    let root = roots.get(((to & !MARK_BIT) as usize).saturating_sub(1)).copied();
                    if let (Some(root), Some(slot)) = (root, roots.get_mut(from as usize)) {
                        *slot = root;
                    }
                }
            }
        }
        Ok(roots)
    }

    /// 字形 `i` の位置に、相手（番号 ＋ 1 と、記号の結びかの桁）の位置を足す：つなぎは縦だけ、記号は横だけ（縦は付けたときに足した）。
    fn follow(&mut self, i: usize, to: u32, before: &[i64]) {
        let j = ((to & !MARK_BIT) as usize).saturating_sub(1);
        let Some(other) = self.pos.get(j).copied() else { return };
        let Some(own) = self.pos.get_mut(i) else { return };
        if to & MARK_BIT == 0 {
            own.y_offset = own.y_offset.saturating_add(other.y_offset);
        } else {
            let at = |k: usize| before.get(k).copied().unwrap_or(0);
            let x = i64::from(own.x_offset)
                .saturating_add(i64::from(other.x_offset))
                .saturating_sub(at(i).saturating_sub(at(j)));
            own.x_offset = narrow(x);
        }
    }

    /// 値の記録 `r`（形 `format`。位置は `d` の頭から）を、字形 `i` の位置に足す。
    fn add_value(&mut self, cx: &mut Cx<'_, '_, '_>, i: usize, d: &[u8], r: &[u8], format: u16) -> Result<(), Stop> {
        let mut at = 0usize;
        let mut sums = [0i32; 4];
        // 手間：決まった数（差分は `device_delta` が払う）
        for bit in 0..8usize {
            if !1u16.checked_shl(bit as u32).is_some_and(|b| format & b != 0) {
                continue;
            }
            let v = if bit < 4 {
                i32::from(i16_at(r, at).unwrap_or(0))
            } else {
                round_delta(device_delta(cx, offset16_at(r, at).and_then(|o| tail(d, o)))?)
            };
            if let Some(s) = sums.get_mut(bit & 3) {
                *s = s.saturating_add(v);
            }
            at = at.saturating_add(2);
        }
        if let Some(p) = self.pos.get_mut(i) {
            let [x, y, advance, _] = sums;
            p.x_offset = p.x_offset.saturating_add(x);
            p.y_offset = p.y_offset.saturating_add(y);
            // 縦の送りは縦書きだけ（M6）
            p.x_advance = p.x_advance.saturating_add(advance);
        }
        Ok(())
    }

    /// 型 2：今の字形と次の字形の組。
    fn adjust_pair(&mut self, cx: &mut Cx<'_, '_, '_>, leaf: Leaf<'_>, g: Glyph) -> Result<bool, Stop> {
        let Leaf { d, index, props, .. } = leaf;
        let Some((first, second)) = u16_at(d, 4).zip(u16_at(d, 6)) else { return Ok(false) };
        let (one, two) = (value_size(first), value_size(second));
        let view = Fixed { glyphs: self.glyphs, at: self.at };
        let Some(k) = cx.neighbor(&view, Way::Ahead, props)? else { return Ok(false) };
        let Some(next) = view.ahead(k).map(|g| g.id) else { return Ok(false) };
        let (base, record) = match u16_at(d, 0) {
            Some(1) => {
                let Some(set) = super::table::table_at(d, 8, usize::from(index)) else { return Ok(false) };
                let size = one.saturating_add(two).saturating_add(2);
                let records = Records::new(set, 2, u16_at(set, 0).map_or(0, usize::from), size);
                (set, find16(cx.budget, &records, next.0)?.and_then(|r| r.get(2..)))
            }
            Some(2) => {
                let class = |at: usize, id| sub(d, at).map_or(Ok(0), |c| glyph_class(cx.budget, c, id));
                let (a, b) = (class(8, g.id)?, class(10, next)?);
                let (Some(n), Some(m)) = (u16_at(d, 12), u16_at(d, 14)) else { return Ok(false) };
                if a >= n || b >= m {
                    return Ok(false);
                }
                let row = usize::from(a).saturating_mul(usize::from(m)).saturating_add(usize::from(b));
                let size = one.saturating_add(two);
                let at = row.saturating_mul(size).saturating_add(16);
                (d, tail(d, at).and_then(|r| r.get(..size)))
            }
            _ => return Ok(false),
        };
        let Some(record) = record else { return Ok(false) };
        let to = self.at.saturating_add(k);
        self.add_value(cx, self.at, base, record, first)?;
        self.add_value(cx, to, base, record.get(one..).unwrap_or(&[]), second)?;
        // 2 つ目の字形も動かしたなら、その次から続ける
        self.at = if second & VALUE_FORMAT != 0 { to.saturating_add(1) } else { to };
        Ok(true)
    }

    /// 型 3：前の字形の出口を、今の字形の入口に重ねる。
    fn cursive(&mut self, cx: &mut Cx<'_, '_, '_>, leaf: Leaf<'_>) -> Result<bool, Stop> {
        let Leaf { d, index, props, .. } = leaf;
        let records = Records::new(d, 6, u16_at(d, 4).map_or(0, usize::from), 4);
        let point = |cx: &mut Cx<'_, '_, '_>, index: u16, at: usize| {
            let a = records.get(usize::from(index)).and_then(|r| tail(d, offset16_at(r, at)?));
            anchor(cx, a)
        };
        let Some(entry) = point(cx, index, 0)? else { return Ok(false) };
        let view = Fixed { glyphs: self.glyphs, at: self.at };
        let Some(k) = cx.neighbor(&view, Way::Behind, props)? else { return Ok(false) };
        let Some(before) = view.behind(k).map(|g| g.id) else { return Ok(false) };
        let Some(other) = covered(cx.budget, sub(d, 2), before)? else { return Ok(false) };
        let Some(exit) = point(cx, other, 2)? else { return Ok(false) };
        let (i, j) = (self.at.saturating_sub(k).saturating_sub(1), self.at);
        // 横：左に描く字形の送りをその点までにし、右に描く字形を点の分だけ引く。左から右なら左が前の字形（点は出口）、右から左なら左が今の字形
        // （点は入口）
        let (left, right) = if self.rtl { ((j, entry[0]), (i, exit[0])) } else { ((i, exit[0]), (j, entry[0])) };
        if let Some(p) = self.pos.get_mut(left.0) {
            p.x_advance = round_delta(left.1).saturating_add(p.x_offset);
        }
        if let Some(p) = self.pos.get_mut(right.0) {
            let d = round_delta(right.1).saturating_add(p.x_offset);
            p.x_advance = p.x_advance.saturating_sub(d);
            p.x_offset = p.x_offset.saturating_sub(d);
        }
        // 縦：ふつうは前の字形が並びの線に残り、旗が立てば今の字形（つなぎの終わり）が残る
        let y = round_delta(entry[1].saturating_sub(exit[1]));
        let (child, parent, y) = if props.flag & RIGHT_TO_LEFT != 0 { (i, j, y) } else { (j, i, y.saturating_neg()) };
        self.reroot(cx, child, parent)?;
        self.link(child, Link { to: short(parent).saturating_add(1), mark: false });
        self.set_y(child, y);
        // 相手がこの字形に結ばれていたなら（記号として付いていたときも）切る（輪にしない）
        if self.links.get(parent).is_some_and(|l| l.to == short(child).saturating_add(1)) {
            self.link(parent, Link::default());
            self.set_y(parent, 0);
        }
        self.at = j.saturating_add(1);
        Ok(true)
    }

    /// `child` がもう筆記体のつなぎでほかの字形に結ばれていれば、その結びを根まで逆向きにする（`child` が新しい根になる）。新しい
    /// 相手 `parent` に当たれば、その手前まで。向きを変えるのは根の側から：結びが輪になっていたときの値も、これで決まる。
    fn reroot(&mut self, cx: &mut Cx<'_, '_, '_>, child: usize, parent: usize) -> Result<(), Stop> {
        self.path.clear();
        let mut at = child;
        while let Some(to) = self.cursive_link(at) {
            cx.take_steps(1)?;
            self.link(at, Link::default());
            if to == parent {
                break;
            }
            self.path.push(short(at))?;
            at = to;
        }
        // 手間：上で 1 歩ずつ引いた数だけ
        while let Some(from) = self.path.pop() {
            let y = self.y(from as usize);
            self.link(at, Link { to: from.saturating_add(1), mark: false });
            self.set_y(at, y.saturating_neg());
            at = from as usize;
        }
        Ok(())
    }

    fn cursive_link(&self, i: usize) -> Option<usize> {
        self.links.get(i).filter(|l| !l.mark).and_then(|l| (l.to as usize).checked_sub(1))
    }

    fn link(&mut self, i: usize, link: Link) {
        self.linked = true;
        if let Some(l) = self.links.get_mut(i) {
            *l = link;
        }
    }

    fn y(&self, i: usize) -> i32 {
        self.pos.get(i).map_or(0, |p| p.y_offset)
    }

    fn set_y(&mut self, i: usize, y: i32) {
        if let Some(p) = self.pos.get_mut(i) {
            p.y_offset = y;
        }
    }

    /// 字形 `i` の、今の時点の縦の位置（筆記体のつなぎの相手の分も足す。付いた記号は、もう足してある）。
    fn height(&self, cx: &mut Cx<'_, '_, '_>, i: usize) -> Result<i32, Stop> {
        let (mut at, mut y) = (i, self.y(i));
        // つなぎが輪になっていれば、並びの長さだけ見て止まる（本家と同じ値になる）
        for _ in 1..self.links.len() {
            let Some(to) = self.cursive_link(at) else { break };
            cx.take_steps(1)?;
            y = y.saturating_add(self.y(to));
            at = to;
        }
        Ok(y)
    }

    /// 型 4・5：今の字形（記号）を、すぐ前の「記号でない字形」に付ける。
    fn on_base(&mut self, cx: &mut Cx<'_, '_, '_>, leaf: Leaf<'_>, g: Glyph) -> Result<bool, Stop> {
        let Leaf { kind, d, index, .. } = leaf;
        let budget = cx.budget;
        let bases = |id| covered(budget, sub(d, 4), id);
        // 1 → 多で続けて作った字形のうち、付けられるのは 1 つ目（2 つ目からは、この中身のカバレッジにあるときだけ）。型 5 は、すぐ前の字形を
        // 見ずに決める
        let fits = |s: &Self, j: usize, g: &Glyph| {
            let later = if kind == 4 { s.continues(j) } else { g.flags & MULTIPLIED != 0 && g.lig.part != 0 };
            Ok(!later || bases(g.id)?.is_some())
        };
        let Some(to) = self.find_base(cx, fits)? else { return Ok(false) };
        let Some(other) = self.glyphs.get(to).copied() else { return Ok(false) };
        let Some(found) = bases(other.id)? else { return Ok(false) };
        let (Some(marks), Some(array)) = (sub(d, 8), sub(d, 10)) else { return Ok(false) };
        let classes = u16_at(d, 6).unwrap_or(0);
        let (rows, row) = if kind == 4 {
            (array, usize::from(found))
        } else {
            let Some(ligature) = super::table::table_at(array, 0, usize::from(found)) else { return Ok(false) };
            let Some(count) = u16_at(ligature, 0).map(usize::from).filter(|&n| n != 0) else { return Ok(false) };
            // 付く部分を覚えていて、それがこの合字のものならその部分、でなければ最後の部分
            let part = usize::from(g.lig.part);
            let own = g.lig.no != 0 && g.lig.no == other.lig.no && part != 0;
            (ligature, if own { part.min(count) } else { count }.saturating_sub(1))
        };
        self.attach(cx, (marks, index), (rows, row), classes, to)
    }

    /// 字形 `j` が、1 → 多の置き換えで、すぐ前の字形に続けて作ったものか。
    fn continues(&self, j: usize) -> bool {
        let (Some(g), Some(p)) = (self.glyphs.get(j), j.checked_sub(1).and_then(|k| self.glyphs.get(k))) else {
            return false;
        };
        g.flags & p.flags & MULTIPLIED != 0
            && p.flags & MARK == 0
            && g.lig.part != 0
            && g.lig.no == p.lig.no
            && u16::from(g.lig.part) == u16::from(p.lig.part).saturating_add(1)
    }

    /// 記号の付く相手：今の字形の前の、記号でも見えない字でもなく、`fits` に合う初めのもの。前の記号が見た所より前は、もう見ない（前の記号の
    /// 相手が、今の記号の相手にもなる）。
    fn find_base(
        &mut self,
        cx: &mut Cx<'_, '_, '_>,
        fits: impl Fn(&Self, usize, &Glyph) -> Result<bool, Error>,
    ) -> Result<Option<usize>, Stop> {
        if self.searched > self.at {
            (self.base, self.searched) = (None, 0);
        }
        for j in (self.searched..self.at).rev() {
            cx.take_steps(1)?;
            let Some(g) = self.glyphs.get(j) else { break };
            let hidden = g.flags & IGNORABLE != 0 && !(cx.now.keep_zwj && g.flags & ZWJ != 0);
            if hidden || cx.gdef.skips(cx.budget, SKIP_MARKS, g)? {
                continue;
            }
            // feature を切った字に当たれば、その字にも、前の字にも付けない（harfrust は飛ばして前へ進む）
            let on = cx.own_value(g)? != 0;
            if !on || fits(self, j, g)? {
                self.base = on.then_some(j);
                break;
            }
        }
        self.searched = self.at;
        Ok(self.base)
    }

    /// 型 6：今の字形（記号）を、すぐ前の記号に付ける。
    fn on_mark(&mut self, cx: &mut Cx<'_, '_, '_>, leaf: Leaf<'_>, g: Glyph) -> Result<bool, Stop> {
        let Leaf { d, index, props, .. } = leaf;
        // 字形の種類で飛ばす旗は見ず、記号の分類と組だけで飛ばす
        let props = LookupProps { flag: props.flag & !(IGNORE_MARKS | 6), ..props };
        let view = Fixed { glyphs: self.glyphs, at: self.at };
        let Some(k) = cx.neighbor(&view, Way::Behind, props)? else { return Ok(false) };
        let Some(other) = view.behind(k).copied().filter(|o| o.flags & MARK != 0) else { return Ok(false) };
        // 同じ基本の字形か、合字の同じ部分に付くものどうし。違っても、片方が記号の合字なら付ける
        let (a, b) = (g.lig, other.lig);
        let fits = if a.no == b.no { a.no == 0 || a.part == b.part } else { false }
            || a.no != b.no && (a.no != 0 && a.part == 0 || b.no != 0 && b.part == 0);
        if !fits {
            return Ok(false);
        }
        let Some(row) = covered(cx.budget, sub(d, 4), other.id)? else { return Ok(false) };
        let (Some(marks), Some(array)) = (sub(d, 8), sub(d, 10)) else { return Ok(false) };
        let to = self.at.saturating_sub(k).saturating_sub(1);
        self.attach(cx, (marks, index), (array, usize::from(row)), u16_at(d, 6).unwrap_or(0), to)
    }

    /// 記号の点（`marks` の `index` 番目）を、相手 `to` の点（`rows` の `row` 行の、記号の分類の列）に重ねる。
    fn attach(
        &mut self,
        cx: &mut Cx<'_, '_, '_>,
        (marks, index): (&[u8], u16),
        (rows, row): (&[u8], usize),
        classes: u16,
        to: usize,
    ) -> Result<bool, Stop> {
        let marks_at = Records::new(marks, 2, u16_at(marks, 0).map_or(0, usize::from), 4);
        let Some(record) = marks_at.get(usize::from(index)) else { return Ok(false) };
        let Some(class) = u16_at(record, 0).filter(|&c| c < classes) else { return Ok(false) };
        let size = usize::from(classes).saturating_mul(2);
        let table = Records::new(rows, 2, u16_at(rows, 0).map_or(0, usize::from), size);
        let own = offset16_at(record, 2).and_then(|at| tail(marks, at));
        let other = table.get(row).and_then(|r| tail(rows, offset16_at(r, usize::from(class).saturating_mul(2))?));
        // 相手に点がなければ付けない（あとの中身が付けるかもしれない）
        let Some(there) = anchor(cx, other)? else { return Ok(false) };
        let here = anchor(cx, own)?.unwrap_or([0, 0]);
        let y = self.height(cx, to)?;
        if let Some(p) = self.pos.get_mut(self.at) {
            p.x_offset = round_delta(there[0].saturating_sub(here[0]));
            p.y_offset = round_delta(there[1].saturating_sub(here[1])).saturating_add(y);
        }
        self.link(self.at, Link { to: short(to).saturating_add(1), mark: true });
        self.at = self.at.saturating_add(1);
        Ok(true)
    }
}

/// 結びの相手の番号に重ねて、記号の結びかを書く桁（字形の数は 2³¹ に届かない）。
const MARK_BIT: u32 = 1 << 31;

fn short(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(0) & !MARK_BIT
}

fn narrow(v: i64) -> i32 {
    i32::try_from(v).unwrap_or(if v < 0 { i32::MIN } else { i32::MAX })
}

/// 形 `format` の値の記録の大きさ（上の 8 桁は予約で、数えない）。
fn value_size(format: u16) -> usize {
    ((format & VALUE_FORMAT).count_ones() as usize).saturating_mul(2)
}

/// 点の座標（16.16。形 1〜3。形 2 の輪郭の点の番号はヒンティングのためのもので、見ない）。端数の丸めは
/// 呼び手がする：記号の点とつなぎの縦は 2 点の差を取ってから、つなぎの横は 1 つずつ（HarfBuzz と同じ）。
fn anchor(cx: &mut Cx<'_, '_, '_>, d: Option<&[u8]>) -> Result<Option<[i64; 2]>, Stop> {
    let Some(d) = d else { return Ok(None) };
    let (Some(format), Some(x), Some(y)) = (u16_at(d, 0), i16_at(d, 2), i16_at(d, 4)) else { return Ok(None) };
    let mut at = [i64::from(x) << 16, i64::from(y) << 16];
    if format == 3 {
        // 手間：決まった数（差分は `device_delta` が払う）
        for (v, k) in at.iter_mut().zip([6usize, 8]) {
            *v = v.saturating_add(device_delta(cx, sub(d, k))?);
        }
    }
    Ok((1..=3).contains(&format).then_some(at))
}

/// 可変の差分（16.16。VariationIndex の表。ヒンティングの表なら 0）。
fn device_delta(cx: &mut Cx<'_, '_, '_>, d: Option<&[u8]>) -> Result<i64, Stop> {
    let Some(d) = d.filter(|d| u16_at(d, 4) == Some(0x8000)) else { return Ok(0) };
    let plan = cx.plan;
    let (Some(at), false) = (u16_at(d, 0).zip(u16_at(d, 2)), plan.scalars.is_empty()) else { return Ok(0) };
    let (sum, columns) = cx.gdef.store_delta(cx.budget, at, plan.scalars.as_slice())?;
    cx.take_steps(columns)?;
    Ok(sum)
}

impl View for Placing<'_, '_> {
    fn ahead(&self, k: usize) -> Option<&Glyph> {
        self.glyphs.get(self.at.checked_add(k)?)
    }

    fn behind(&self, k: usize) -> Option<&Glyph> {
        self.glyphs.get(self.at.checked_sub(k)?.checked_sub(1)?)
    }
}

impl Target for Placing<'_, '_> {
    fn total(&self) -> usize {
        self.glyphs.len()
    }

    fn at(&self) -> usize {
        self.at
    }

    fn go(&mut self, to: usize) -> Result<(), Error> {
        self.at = to;
        Ok(())
    }

    fn leaf(&mut self, cx: &mut Cx<'_, '_, '_>, leaf: Leaf<'_>) -> Result<bool, Stop> {
        let Some(&g) = self.glyphs.get(self.at) else { return Ok(false) };
        let Leaf { kind, d, index, .. } = leaf;
        match (kind, u16_at(d, 0)) {
            (1, Some(format @ (1 | 2))) => {
                let Some(values) = u16_at(d, 4) else { return Ok(false) };
                let size = value_size(values);
                let at = if format == 1 {
                    6
                } else if u16_at(d, 6).is_some_and(|n| index < n) {
                    usize::from(index).saturating_mul(size).saturating_add(8)
                } else {
                    return Ok(false);
                };
                self.add_value(cx, self.at, d, tail(d, at).unwrap_or(&[]), values)?;
                self.at = self.at.saturating_add(1);
                Ok(true)
            }
            (2, _) => self.adjust_pair(cx, leaf, g),
            (3, Some(1)) => self.cursive(cx, leaf),
            (4 | 5, Some(1)) => self.on_base(cx, leaf, g),
            (6, Some(1)) => self.on_mark(cx, leaf, g),
            _ => Ok(false),
        }
    }
}

#[cfg(test)]
mod tests;
