//! 木の画像（M3 の C7。ADR-16・ADR-172・FR-IMG-02）。
//!
//! 描く木に入りうる data: のラスターの画像の要素（`Document::images`。`<image>` と、filter の直下の feImage：M4 の単位 C3）を、
//! 呼び手のデコーダで木を作る段の初めに 1 度だけ読む。壊れた画像（data: の URL が解けない・デコーダが壊れていると言うか大きさを
//! 0 と言う・`<image>` の href が `#` で始まる。一覧に入る）は描かずに、要素ごとに警告を報告に載せる（ADR-180）。feImage の `#`
//! の href は要素の参照（型紙。M4 の単位 C2）で、一覧に入らない。
//! href の値が同じ要素は 1 度だけ読む（値の FNV-1a の 64 ビットと長さで並べ、同じ鍵の続きは先頭とバイトで比べる。比べは
//! 続きの先頭とだけ：同じ鍵で違う値が多くても手間は値の長さの和に比例する）。画素は RGBA8 の乗算済みで木が持つ（r・g・b は α に
//! 切り詰める）。
//!
//! 見積もり（[`estimate`]）は、木を作る段と同じ道（並べと data: の URL の読みと `size`）を見積もりの段で走らせて払った手間を
//! 測り、木を作る段の 2 度目の読み・画素の埋め・切り詰めを足す（同じ入力なら同じ量を払う。D2）。

use crate::budget::Budget;
use crate::cost;
use crate::doc::Document;
use crate::error::{Error, Feature, Stage, Unsupported};
use crate::image::data_url::{self, Parsed};
use crate::image::{ImageDecoder, error_of};
use crate::mem::{MVec, Plain, bytes_eq, lower_bound, stable_sort};
use crate::pixmap::PixmapMut;
use crate::xml::NONE;

/// 木の画像（画素は [`crate::tree::Tree::image_px`] の `off` から `w × h × 4` バイト）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ImageRec {
    pub(crate) off: u64,
    pub(crate) w: u32,
    pub(crate) h: u32,
}

impl Plain for ImageRec {}

/// 画像の要素ごとの記録（要素の番号の順）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ImageEntry {
    hash: u64,
    node: u32,
    len: u32,
    /// 同じ値の先頭の要素の記録の番号（自分が先頭なら自分）
    rep: u32,
    /// 画像の番号（[`ImageRec`]。読むまでと、大きさの分からない壊れた画像は NONE）
    rec: u32,
    /// 壊れた画像なら 1、data: の URL そのものが壊れていれば [`BAD_URL`]（同じ値の続きは先頭と同じ。描かずに警告。`decode` が
    /// 壊れていると言った画像は `rec` の大きさを外接矩形に使う）
    broken: u32,
    pad: u32,
}

impl Plain for ImageEntry {}

/// [`ImageEntry::broken`]：data: の URL を読めない（画像の中身まで届かない）。
const BAD_URL: u32 = 2;

/// 並べる鍵（値の鍵と、記録の番号）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct HrefKey {
    hash: u64,
    len: u32,
    at: u32,
}

impl Plain for HrefKey {}

/// 値の 1 バイトを鍵にする手間。
const HASH_BYTE: u64 = 1;
/// 鍵を求めるときに手間を払う塊のバイト数。
const CHUNK: usize = 4096;
/// デコーダを 1 度呼ぶ決まった手間（中の手間は呼び手の責め。勘定の外）。
const CALL_WORK: u64 = cost::OP_STEP * 8;
/// 1 画素の r・g・b を α に切り詰める手間。
const CLAMP_PIXEL: u64 = 1;

/// 読んだ画像の表。
pub(crate) struct Images<'b> {
    entries: MVec<'b, ImageEntry>,
    pub(crate) recs: MVec<'b, ImageRec>,
    pub(crate) px: MVec<'b, u8>,
    /// デコーダに画像を 1 つでも渡したか（報告にデコーダの識別子を載せる。壊れていると言われても：描くかがデコーダに依る）
    pub(crate) used: bool,
    /// 壊れた画像の要素の入力の位置（要素の順。報告の警告）
    pub(crate) broken: MVec<'b, u64>,
}

impl<'b> Images<'b> {
    /// 1 つも読んでいないもの。
    pub(crate) fn none(budget: &'b Budget<'b>) -> Images<'b> {
        Images {
            entries: MVec::new(budget),
            recs: MVec::new(budget),
            px: MVec::new(budget),
            used: false,
            broken: MVec::new(budget),
        }
    }

    /// 要素 `node` の記録（なければ None）。
    fn entry(&self, node: u32) -> Option<&ImageEntry> {
        let e = self.entries.as_slice();
        let i = lower_bound(e, |x| x.node < node);
        e.get(i).filter(|x| x.node == node)
    }

    /// 要素 `node` の href が読む画像（data: の画像か、`<image>` の `#` の参照。壊れたものも）か（href のない・空の・外を指す
    /// 画像と、feImage の `#` の参照は偽）。
    pub(crate) fn listed(&self, node: u32) -> bool {
        self.entry(node).is_some()
    }

    /// 記録の数（[`Images::of`] の 2 分の探索の手間を払うため）。
    pub(crate) fn count(&self) -> usize {
        self.entries.len()
    }

    /// 要素 `node` の画像の番号（読んでいない・壊れた画像なら None）。
    pub(crate) fn of(&self, node: u32) -> Option<u32> {
        self.entry(node).filter(|x| x.broken == 0).map(|x| x.rec).filter(|&r| r != NONE)
    }

    /// feImage の要素 `node` の画像の番号（[`Images::of`]。なければ NONE）と、href が読めた data: の URL か（中身の画像が壊れて
    /// いてもよい：Chrome はそれを同じ生成元の透明な画像とみて、feDisplacementMap の地図に使う。外を指す・`#` の参照・読めない
    /// data: の URL は偽。M4 の単位 E2c）。
    pub(crate) fn of_filter(&self, node: u32) -> (u32, bool) {
        let Some(e) = self.entry(node) else { return (NONE, false) };
        (if e.broken == 0 { e.rec } else { NONE }, e.broken != BAD_URL)
    }

    /// 要素 `node` の、大きさの分かる壊れた画像（デコーダが大きさを言い、`decode` で壊れていると言った）の大きさ（Chrome は
    /// 描かないが、width・height の auto をこの大きさにした表示の領域を外接矩形に入れる。ADR-181 (1)）。
    pub(crate) fn broken_size(&self, node: u32) -> Option<(u32, u32)> {
        let e = self.entry(node).filter(|x| x.broken != 0 && x.rec != NONE)?;
        self.recs.get(e.rec as usize).map(|r| (r.w, r.h))
    }
}

/// 木を作る段の画像の見積もり（手間・確保の山・持ち続ける量・壊れた画像の警告の数の上限・デコーダに渡すか）。
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct ImageCost {
    pub(crate) work: u64,
    pub(crate) peak: u64,
    pub(crate) held: u64,
    /// 警告の数の上限（要素の数。読むまで壊れているか分からない画像がある）
    pub(crate) warns: u64,
    pub(crate) used: bool,
}

/// FNV-1a の 64 ビット（塊ごとに手間を払う）。
fn hash(v: &[u8], budget: &Budget<'_>) -> Result<u64, Error> {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    let mut k = 0usize;
    while k < v.len() {
        let e = k.saturating_add(CHUNK).min(v.len());
        budget.spend((e.saturating_sub(k) as u64).saturating_mul(HASH_BYTE).saturating_add(1))?;
        for &c in v.get(k..e).unwrap_or(&[]) {
            h = (h ^ u64::from(c)).wrapping_mul(0x0000_0100_0000_01b3);
        }
        k = e;
    }
    Ok(h)
}

/// 要素の href の値（なければ空）。
fn href_of<'a>(d: &'a Document<'_>, node: u32, budget: &Budget<'_>) -> Result<&'a [u8], Error> {
    let Some(n) = d.xml.node(node) else { return Ok(&[]) };
    Ok(crate::doc::needs::image_href(&d.xml, d.input, n, budget)?.unwrap_or(&[]))
}

/// 要素の入力の位置。
fn pos_of(d: &Document<'_>, node: u32) -> u64 {
    d.xml.node(node).map_or(0, |n| u64::from(n.pos))
}

/// 要素の記録を作り、同じ値の先頭を決める。
fn entries<'b>(d: &Document<'_>, budget: &'b Budget<'b>) -> Result<MVec<'b, ImageEntry>, Error> {
    let nodes = d.images.as_slice();
    let mut out: MVec<'b, ImageEntry> = MVec::with_capacity(budget, nodes.len())?;
    let mut keys: MVec<'_, HrefKey> = MVec::with_capacity(budget, nodes.len())?;
    for (i, &node) in nodes.iter().enumerate() {
        budget.spend(cost::OP_STEP)?;
        let v = href_of(d, node, budget)?;
        let len = u32::try_from(v.len()).map_err(|_| budget.too_large())?;
        let at = u32::try_from(i).map_err(|_| budget.too_large())?;
        let h = hash(v, budget)?;
        out.push(ImageEntry { hash: h, node, len, rep: at, rec: NONE, broken: 0, pad: 0 })?;
        keys.push(HrefKey { hash: h, len, at })?;
    }
    stable_sort(budget, keys.as_mut_slice(), |a, b| (a.hash, a.len) < (b.hash, b.len))?;
    let ks = keys.as_slice();
    let mut i = 0usize;
    while let Some(head) = ks.get(i).copied() {
        let hv = out.get(head.at as usize).map_or(NONE, |e| e.node);
        let head_v = href_of(d, hv, budget)?;
        let mut j = i.saturating_add(1);
        while let Some(k) = ks.get(j).copied().filter(|k| (k.hash, k.len) == (head.hash, head.len)) {
            let v = href_of(d, out.get(k.at as usize).map_or(NONE, |e| e.node), budget)?;
            if bytes_eq(budget, v, head_v)?
                && let Some(e) = out.get_mut(k.at as usize)
            {
                e.rep = head.at;
            }
            j = j.saturating_add(1);
        }
        i = j;
    }
    Ok(out)
}

/// 画像 1 つの大きさ（バイト数。あふれれば None。幅か高さが 0 の画像は [`size_of_image`] が壊れた画像にした）。
fn image_bytes(w: u32, h: u32) -> Option<u64> {
    u64::from(w).checked_mul(u64::from(h))?.checked_mul(4)
}

/// data: の URL を読み、MIME の型（SVG なら `Unsupported`）と本体を返す。壊れた data: の URL と data: でない href（一覧には
/// data: と `#` で始まるものしか入らない）は None（壊れた画像）。
fn read<'b>(v: &[u8], position: u64, budget: &'b Budget<'b>) -> Result<Option<data_url::DataUrl<'b>>, Error> {
    match data_url::parse(v, budget)? {
        Parsed::NotData | Parsed::Bad => Ok(None),
        Parsed::Data(u) => {
            if u.mime.as_slice() == b"image/svg+xml" {
                return Err(Error::Unsupported(Unsupported { feature: Feature::NestedSvg, position: Some(position) }));
            }
            Ok(Some(u))
        }
    }
}

/// デコーダの大きさ（デコーダが壊れていると言うか、幅か高さが 0 なら None：壊れた画像）。
fn size_of_image(
    dec: &dyn ImageDecoder,
    u: &data_url::DataUrl<'_>,
    position: u64,
    stage: Stage,
) -> Result<Option<(u32, u32)>, Error> {
    let mime = core::str::from_utf8(u.mime.as_slice()).unwrap_or("text/plain");
    match dec.size(mime, u.body.as_slice()) {
        Ok(s) if s.width != 0 && s.height != 0 => Ok(Some((s.width, s.height))),
        Ok(_) => Ok(None),
        Err(e) => error_of(e, position, stage).map_or(Ok(None), Err),
    }
}

/// 1 度目の読み：href を読み、data: の URL ならデコーダに大きさを聞く（None は壊れた画像。デコーダがなければ、画像の要素の
/// data: のラスターの画像は見積もりの段が `Unsupported` を返した）。`used` はデコーダに渡したら真にする。
fn first_read(
    d: &Document<'_>,
    dec: Option<&dyn ImageDecoder>,
    node: u32,
    used: &mut bool,
    budget: &Budget<'_>,
) -> Result<Option<(u32, u32)>, Error> {
    let budget = budget_ref(budget);
    let v = href_of(d, node, budget)?;
    let pos = pos_of(d, node);
    let Some(u) = read(v, pos, budget)? else { return Ok(None) };
    let Some(dec) = dec else {
        return Err(Error::Unsupported(Unsupported { feature: Feature::Image, position: Some(pos) }));
    };
    *used = true;
    // 大きさの誤りは見積もりの段と同じ誤りにする（D2）
    size_of_image(dec, &u, pos, Stage::EstimateBuild)
}

/// 木を作る段の画像の見積もり（画像の要素があるときだけ呼ぶ）。並べと 1 度目の読みは見積もりの段で走らせて払った手間を
/// そのまま使う。
pub(crate) fn estimate(
    d: &Document<'_>,
    dec: Option<&dyn ImageDecoder>,
    budget: &Budget<'_>,
) -> Result<ImageCost, Error> {
    let budget = budget_ref(budget);
    let w0 = budget.work();
    let list = entries(d, budget)?;
    let w_entries = budget.work().saturating_sub(w0);
    let (mut w_read, mut total, mut max_len, mut reps, mut used) = (0u64, 0u64, 0u64, 0u64, false);
    for (i, e) in list.as_slice().iter().enumerate() {
        if e.rep as usize != i {
            continue;
        }
        // 木を作る段は先頭の要素ごとに href を 2 度引いて読む（引く手間も測る）。壊れた data: の URL も読む途中まで確保する
        let w1 = budget.work();
        max_len = max_len.max(u64::from(e.len));
        let size = first_read(d, dec, e.node, &mut used, budget)?;
        w_read = w_read.saturating_add(budget.work().saturating_sub(w1));
        let Some((w, h)) = size else { continue };
        let bytes = image_bytes(w, h).ok_or_else(|| budget.too_large())?;
        total = total.saturating_add(bytes);
        reps = reps.saturating_add(1);
    }
    let n = list.len() as u64;
    let entry = size_of::<ImageEntry>() as u64;
    let rec = size_of::<ImageRec>() as u64;
    // 木を作る段：並べ・1 度目の読みと大きさ（同じ手間）・2 度目の読み・画素の置き場の埋め・デコーダの呼び出し・切り詰め・
    // 表に積む分・先頭の印を続きに移す分・壊れた画像の位置を集める分
    let work = w_entries
        .saturating_add(w_read.saturating_mul(2))
        .saturating_add(reps.saturating_mul(CALL_WORK.saturating_mul(2).saturating_add(cost::ALLOC_STEP)))
        .saturating_add(cost::fill(total))
        .saturating_add((total / 4).saturating_mul(CLAMP_PIXEL))
        .saturating_add(reps.saturating_mul(cost::OP_STEP.saturating_add(cost::copy(rec).saturating_mul(2))))
        .saturating_add(crate::doc::weights::grow_work(reps, rec))
        .saturating_add(n.saturating_mul(cost::OP_STEP.saturating_mul(2)))
        .saturating_add(n.saturating_mul(cost::OP_STEP.saturating_mul(2).saturating_add(cost::copy(8))))
        .saturating_add(cost::ALLOC_STEP.saturating_mul(5));
    // 確保の山：記録と並べの鍵（並べの作業の領域を含む）・画像の表・画素・1 つの data: の URL の読み・壊れた画像の位置
    let keys = n.saturating_mul(size_of::<HrefKey>() as u64);
    // 画像の表は 1 つずつ伸ばし、木の終わりに詰めて写す
    let recs = crate::doc::weights::grow_bytes(reps, rec).saturating_add(reps.saturating_mul(rec));
    let peak = n
        .saturating_mul(entry)
        .saturating_add(keys.saturating_mul(2))
        .saturating_add(recs)
        .saturating_add(total)
        .saturating_add(data_url::bytes_bound(max_len))
        .saturating_add(n.saturating_mul(8));
    let held = reps.saturating_mul(rec).saturating_add(total);
    Ok(ImageCost { work, peak, held, warns: n, used })
}

/// 画像を読む（画像の要素がなければ何もしない。デコーダがなければ、data: のラスターの画像の要素は見積もりの段が
/// `Unsupported` を返したので、`#` で始まる href の画像だけ）。
pub(crate) fn decode_all<'b>(
    d: &Document<'_>,
    dec: Option<&dyn ImageDecoder>,
    budget: &'b Budget<'b>,
) -> Result<Images<'b>, Error> {
    if d.images.is_empty() {
        return Ok(Images {
            entries: MVec::new(budget),
            recs: MVec::new(budget),
            px: MVec::new(budget),
            used: false,
            broken: MVec::new(budget),
        });
    }
    let mut list = entries(d, budget)?;
    // 1 度目：大きさ（先頭の要素だけ）
    let mut recs: MVec<'b, ImageRec> = MVec::new(budget);
    let mut total = 0u64;
    let mut used = false;
    for i in 0..list.len() {
        let Some(e) = list.get(i).copied() else { break };
        if e.rep as usize != i {
            continue;
        }
        // デコーダに渡さずに壊れていると決まったのは、URL そのものを読めないもの
        let mut asked = false;
        let size = first_read(d, dec, e.node, &mut asked, budget)?;
        used |= asked;
        let Some((w, h)) = size else {
            if let Some(x) = list.get_mut(i) {
                x.broken = if asked { 1 } else { BAD_URL };
            }
            continue;
        };
        let bytes = image_bytes(w, h).ok_or_else(|| budget.too_large())?;
        let at = u32::try_from(recs.len()).map_err(|_| budget.too_large())?;
        recs.push(ImageRec { off: total, w, h })?;
        total = total.checked_add(bytes).ok_or_else(|| budget.too_large())?;
        if let Some(x) = list.get_mut(i) {
            x.rec = at;
        }
    }
    let mut px: MVec<'b, u8> = MVec::with_capacity(budget, usize::try_from(total).map_err(|_| budget.too_large())?)?;
    px.resize_to(px.capacity(), 0)?;
    // 2 度目：読む（大きさを返した画像だけ。デコーダが壊れていると言えば描かない）
    for i in 0..list.len() {
        let Some(e) = list.get(i).copied() else { break };
        if e.rep as usize != i || e.rec == NONE {
            continue;
        }
        let Some(dec) = dec else { break };
        let Some(r) = recs.get(e.rec as usize).copied() else { continue };
        let v = href_of(d, e.node, budget)?;
        let pos = pos_of(d, e.node);
        let Some(u) = read(v, pos, budget)? else { continue };
        let mime = core::str::from_utf8(u.mime.as_slice()).unwrap_or("text/plain");
        budget.spend(CALL_WORK.saturating_mul(2))?;
        let start = usize::try_from(r.off).map_err(|_| budget.too_large())?;
        let len = usize::try_from(image_bytes(r.w, r.h).unwrap_or(0)).map_err(|_| budget.too_large())?;
        let Some(buf) = px.as_mut_slice().get_mut(start..start.saturating_add(len)) else { continue };
        let stride = (r.w as usize).saturating_mul(4);
        let mut out = PixmapMut::new(buf, r.w, r.h, stride)?;
        let decoded = dec.decode(mime, u.body.as_slice(), &mut out);
        drop(u);
        match decoded {
            Ok(()) => clamp_premultiplied(buf, budget)?,
            Err(err) => {
                if let Some(err) = error_of(err, pos, Stage::Build) {
                    return Err(err);
                }
                // 壊れた画像：描かない（画素の置き場と大きさは残る。大きさは外接矩形に使う）
                if let Some(x) = list.get_mut(i) {
                    x.broken = 1;
                }
            }
        }
    }
    // 同じ値の要素は先頭の画像と印を受け継ぐ。壊れた画像の要素の位置を数える
    let mut n_broken = 0usize;
    for i in 0..list.len() {
        budget.spend(cost::OP_STEP)?;
        let Some(e) = list.get(i).copied() else { break };
        let (rec, broken) = if e.rep as usize != i {
            list.get(e.rep as usize).map_or((NONE, 0), |x| (x.rec, x.broken))
        } else {
            (e.rec, e.broken)
        };
        if let Some(x) = list.get_mut(i) {
            x.rec = rec;
            x.broken = broken;
        }
        n_broken = n_broken.saturating_add(usize::from(broken != 0));
    }
    let mut broken: MVec<'b, u64> = MVec::with_capacity(budget, n_broken)?;
    for e in list.as_slice() {
        budget.spend(cost::OP_STEP)?;
        if e.broken != 0 {
            broken.push(pos_of(d, e.node))?;
        }
    }
    Ok(Images { entries: list, recs, px, used, broken })
}

/// 乗算済みの r・g・b を α に切り詰める（デコーダの誤りで値が式の外へ出ない）。塊ごとに払う。
fn clamp_premultiplied(buf: &mut [u8], budget: &Budget<'_>) -> Result<(), Error> {
    // 塊は中止の間隔の半分の画素（1 回の払いが間隔に届かない）
    let per = (crate::budget::chunk_len(CLAMP_PIXEL) / 2).saturating_mul(4).max(4);
    let mut k = 0usize;
    while k < buf.len() {
        let e = k.saturating_add(per).min(buf.len());
        budget.spend((e.saturating_sub(k) as u64 / 4).max(1).saturating_mul(CLAMP_PIXEL))?;
        let mut i = k;
        while i.saturating_add(4) <= e {
            if let Some(p) = buf.get_mut(i..i.saturating_add(4)) {
                let a = p.get(3).copied().unwrap_or(0);
                for c in p.iter_mut().take(3) {
                    if *c > a {
                        *c = a;
                    }
                }
            }
            i = i.saturating_add(4);
        }
        k = e;
    }
    Ok(())
}

fn budget_ref<'a>(b: &'a Budget<'_>) -> &'a Budget<'a> {
    b
}

#[cfg(test)]
mod tests;
