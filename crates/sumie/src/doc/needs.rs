//! 描く木を作るのに要るもの（architecture.md §3.1・FR-IMG-01・ADR-37 (3)）。
//!
//! - 文字：`text` 要素があるか（Kura と同じに要素の有無で決める）
//! - 画像：描く木に入りうる `<image>`・`<feImage>` の画像を、根から描く道（子と、中身を作る参照の辺）でたどって数える。
//!   描かない入れ物（defs・symbol・clipPath・mask・pattern・marker・グラデーション・知らない要素など）の子は、参照の辺で
//!   入ったときだけたどる。filter の子は filter の並びの辺（`EDGE_FILTER`）で入ったときだけたどる（use などで指した filter は
//!   描かない）。`display: none` の部分木・条件が偽の要素・選ばれない switch の子は除くが、filter の直下の fe… には display と
//!   自分の条件が効かない（Chrome と同じ）。clipPath の中の画像は描かないので数えない。feImage は filter の直下のものだけを
//!   数え（ほかの道で入った feImage は描かないので、辺もたどらない）、一覧（木を作る段が読むもの）には data: のラスターの画像
//!   だけを入れる（`#` の href は要素への辺。M4 の単位 C3）
//! - 画像の種類：`data:image/svg+xml` と `.svg` は SVG の画像（読めない）、ほかの `data:` と外の画像はラスター（呼び手の
//!   デコーダが要る）

use crate::budget::Budget;
use crate::cost;
use crate::css::sheet::Sheet;
use crate::doc::refs::{
    EDGE_CLIP, EDGE_FILTER, EDGE_HREF, EDGE_TEXT, EDGE_USE, HIDDEN_SELF, HIDDEN_SWITCH, HIDDEN_SWITCH_USE, Refs, fits,
    not_rendered, renders_children,
};
use crate::error::Error;
use crate::mem::{Frozen, MVec, stable_sort};
use crate::style::cascade::{Specified, Styles, WIDE_INHERIT, WIDE_NONE, spec_of};
use crate::style::computed::Bufs;
use crate::style::props::lookup;
use crate::style::shadow::Sweep;
use crate::values::Values;
use crate::xml::{self, KIND_ELEMENT, NONE, NS_NONE, NS_SVG, NS_XLINK, XmlDoc};

/// 描く木を作るのに要るもの。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Needs {
    /// 文字がある（`text` 要素がある）
    pub text: bool,
    /// 描く木に入りうるラスターの画像がある（呼び手の画像のデコーダが要る）
    pub raster_images: bool,
    /// 描く木に入りうる SVG の画像がある（入れ子の SVG は読まない：木を作る段は `Unsupported`）
    pub svg_images: bool,
}

/// 知っている要素（知らない要素は子ごと描かない。FR-ST-02）。
pub(crate) fn known(local: &[u8]) -> bool {
    not_rendered(local)
        || matches!(
            local,
            b"svg"
                | b"g"
                | b"a"
                | b"switch"
                | b"use"
                | b"image"
                | b"text"
                | b"tspan"
                | b"textPath"
                | b"tref"
                | b"rect"
                | b"circle"
                | b"ellipse"
                | b"line"
                | b"polyline"
                | b"polygon"
                | b"path"
                | b"stop"
        )
        || local.starts_with(b"fe")
}

/// 文書の要るものを決める。描く木に入りうる `<image>` のうち href が data: のラスターの画像か `#` で始まるものの要素と、
/// 描く木に入りうる feImage のうち href が data: のラスターの画像のもの（M4 の単位 C3）の要素（文書の順で重なりなし。木を作る段が
/// 呼び手のデコーダで読むか、壊れた画像として警告にする。ADR-172・ADR-180）も返す。
pub(crate) fn needs<'b>(
    doc: &XmlDoc,
    input: &[u8],
    sheet: &Sheet,
    styles: &Styles,
    refs: &Refs,
    budget: &'b Budget<'b>,
) -> Result<(Needs, Frozen<u32>), Error> {
    let mut images: MVec<'b, u32> = MVec::new(budget);
    let out = needs_into(doc, input, sheet, styles, refs, &mut images, budget)?;
    // 同じ要素は文脈ごとに来うるので、並べて重なりを除く
    stable_sort(budget, images.as_mut_slice(), |a, b| a < b)?;
    let mut keep = 0usize;
    for k in 0..images.len() {
        budget.spend(cost::OP_STEP)?;
        let Some(x) = images.get(k).copied() else { break };
        if keep > 0 && images.get(keep.saturating_sub(1)) == Some(&x) {
            continue;
        }
        if let Some(y) = images.get_mut(keep) {
            *y = x;
        }
        keep = keep.saturating_add(1);
    }
    images.truncate(keep);
    Ok((out, images.freeze()))
}

/// [`needs`] の中身（`images` に data: のラスターの画像と `#` で始まる href の画像の要素と、data: のラスターの画像の feImage を
/// 積む）。
fn needs_into(
    doc: &XmlDoc,
    input: &[u8],
    sheet: &Sheet,
    styles: &Styles,
    refs: &Refs,
    images: &mut MVec<'_, u32>,
    budget: &Budget<'_>,
) -> Result<Needs, Error> {
    let budget = budget_ref(budget);
    let nodes = doc.nodes.as_slice();
    let mut out = Needs::default();
    // 文字は要素の有無
    for n in nodes {
        budget.spend(cost::OP_STEP)?;
        if n.kind == KIND_ELEMENT && n.ns == NS_SVG && n.local.of(input) == b"text" {
            out.text = true;
            break;
        }
    }
    // 根が svg の要素でなければ何も描かない
    if !nodes.first().is_some_and(|n| n.kind == KIND_ELEMENT && n.ns == NS_SVG && n.local.of(input) == b"svg") {
        return Ok(out);
    }
    let ids = [lookup(b"display", false), lookup(b"content-visibility", false)];
    let bufs = crate::doc::value_bufs(doc, input, sheet, styles);
    // 影の木があれば、節ごとに「どの文脈でも隠れる」印を文書の順に求めておく（なければ空で、節ごとに文書の値を読む）
    let flags = shadow_flags(doc, styles, ids, bufs, budget)?;
    // 節（XML の節と、受け継がない参照の並びの節）
    let total = refs.start.len().saturating_sub(1);
    // 中をたどった印（文脈ごと）：1 子の辺で文字の外・4 子の辺で文字の中・2 参照の辺・8 filter の並びの辺。印は確かめを
    // 通ったときだけ付ける（子の辺で隠れた要素も参照の辺で来たら見る。結果が文書の順に依らない。文書の 2 回目のレビュー）
    let mut seen: MVec<'_, u8> = MVec::with_capacity(budget, total)?;
    seen.resize_to(total, 0)?;
    // 行く節の積み上げ（節の番号 << 4 ＋ filter の並びの辺で入ったか・filter の中・文字の中・参照の辺で入ったかの印）
    let mut stack: MVec<'_, u64> = MVec::new(budget);
    stack.push(0)?;
    while let Some(item) = stack.pop() {
        let (i, via_ref) = ((item >> 4) as u32, item & 1 != 0);
        let (in_text, in_filter, via_filter) = (item & 2 != 0, item & 4 != 0, item & 8 != 0);
        budget.spend(cost::OP_STEP)?;
        let bit = if via_filter {
            8
        } else if via_ref {
            2
        } else if in_text {
            4
        } else {
            1
        };
        let prev = seen.get(i as usize).copied().unwrap_or(0);
        if prev & bit != 0 {
            continue;
        }
        let Some(n) = nodes.get(i as usize) else {
            // 並びの節：参照先へ（参照の辺で入ったものとして）
            if let Some(x) = seen.get_mut(i as usize) {
                *x = prev | bit;
            }
            // 輪として取り除いた辺もたどる（M2 は取り除いた参照の先を 1 段だけ描き直す。ADR-86 (1)）
            for e in refs.of(i) {
                budget.spend(cost::OP_STEP)?;
                stack.push(edge_item(e))?;
            }
            continue;
        };
        if n.kind != KIND_ELEMENT {
            continue;
        }
        let local = n.local.of(input);
        if flags.is_empty() {
            budget.unpaid(cost::display_looks(styles.of(i).len()).saturating_add(cost::HIDDEN_LOOK))?;
        }
        // filter の直下の fe…（filter の並びの辺で入った filter の子）には、自分の条件と display が効かない（Chrome は display:
        // none・条件が偽の feImage も描く。M4 の単位 C3 の 1 回目のレビュー。木の型紙も fe… の条件を照らさない：ADR-201 (3)）
        let fe_child = !via_ref && in_filter && local.starts_with(b"fe");
        // 参照の辺で入った描かない入れ物（pattern・marker・mask・symbol・filter など）には、display と自分の条件が効かない
        // （SVG 1.1・2。resvg と同じ。文書の 2 回目のレビュー）
        let referenced_container = via_ref && not_rendered(local);
        // 自分の条件が偽ならどの文脈でも描かない。switch が選ばないのは、参照の辺で入れば効かない
        let hidden = refs.hidden.as_slice().get(i as usize).copied().unwrap_or(0);
        // 根は display: none と偽の条件でも描く（Chrome と同じ。ADR-102 (1)。単位 3 の 5 回目のレビュー）
        let root = i == 0;
        // switch が選ばないのは、文書の中でも use の中身（影の木の選び方。影の木から消える要素は use の中身で描かない）でも
        // 選ばないときだけ（どの文脈でも描かない。単位 B の 1 回目のレビュー）
        let switch_hidden = hidden & HIDDEN_SWITCH != 0
            && (hidden & HIDDEN_SWITCH_USE != 0 || !crate::css::matcher::kept_in_use_shadow(n, input));
        let mut hidden = if referenced_container || root || fe_child {
            0
        } else if via_ref {
            hidden & HIDDEN_SELF
        } else {
            (hidden & HIDDEN_SELF) | if switch_hidden { HIDDEN_SWITCH } else { 0 }
        };
        // 箱を作らない（display: contents かそれを受け継ぎうる）g・use・入れ子の svg と、文字の中の tspan は、自分の条件が偽でも
        // 子を描く（walk・textflow と同じ。単位 B の 3 回目のレビュー）
        if hidden == HIDDEN_SELF && matches!(local, b"g" | b"use" | b"svg" | b"tspan") {
            let contents = match flags.get(i as usize) {
                Some(&f) => f & FLAG_CONTENTS != 0,
                None => maybe_contents(styles.of(i), ids, bufs, budget)?,
            };
            if contents {
                hidden = 0;
            }
        }
        if n.ns != NS_SVG || hidden != 0 || !known(local) {
            continue;
        }
        // 親の文脈で描かれうるか（参照の辺で入った要素は、その種類の中身として見る。filter の中は fe… だけ）
        if !via_ref && in_filter && !local.starts_with(b"fe") {
            continue;
        }
        if !via_ref && !in_filter && !fits(local, in_text) {
            continue;
        }
        // display: none の部分木は描かない（値は walk と同じ読み方：escape を解いて大文字小文字を問わない）。
        // content-visibility: hidden の入れ物・use・参照される symbol の中身は描かない（walk と同じ。単位 3 の 6・7 回目の
        // レビュー）。use の中身の影の木があれば、どの文脈でも隠れるときだけ（ADR-114 (8)）
        if !referenced_container && !root && !fe_child {
            let none = match flags.get(i as usize) {
                Some(&f) => f & FLAG_NONE != 0,
                None => read_word(styles.of(i), ids[0], b"none", bufs, budget)?,
            };
            if none {
                continue;
            }
        }
        let cv_hidden = match flags.get(i as usize) {
            Some(&f) => f & FLAG_CV_HIDDEN != 0,
            None => cv_effective(styles.of(i), local, ids, bufs, budget)?,
        };
        if let Some(x) = seen.get_mut(i as usize) {
            *x = prev | bit;
        }
        // 画像の要素は data: のラスターの画像と `#` で始まる href（壊れた画像）、feImage は data: のラスターの画像だけを積む
        // （feImage の `#` の参照は要素への辺。M4 の単位 C3）。feImage は filter の直下のものだけ（use などの参照の辺で入った
        // feImage は描かない。1 回目のレビュー）
        if local == b"image" || (local == b"feImage" && fe_child) {
            let k = classify(doc, input, n, &mut out, budget)?;
            if k == LISTED_DATA || (k == LISTED_HASH && local == b"image") {
                images.push(i)?;
            }
        }
        // 子（描かない入れ物は参照の辺で入ったときだけ。clipPath の中の画像は描かないので入らない。図形などの子は描かない。
        // filter の子は filter の並びの辺で入ったときだけ：use などで指した filter は描かない。1 回目のレビュー）
        let into = if not_rendered(local) {
            via_ref && local != b"clipPath" && !(local == b"symbol" && cv_hidden) && (local != b"filter" || via_filter)
        } else {
            renders_children(local) && !cv_hidden
        };
        if into {
            let child_text = in_text || local == b"text";
            let child_filter = local == b"filter";
            let flags = (u64::from(child_filter) << 2) | (u64::from(child_text) << 1);
            let mut c = n.first_child;
            while c != NONE {
                budget.spend(cost::OP_STEP)?;
                stack.push((u64::from(c) << 4) | flags)?;
                c = nodes.get(c as usize).map_or(NONE, |x| x.next_sibling);
            }
        }
        // 中身を作る参照の辺（clip-path の中身は画像を描かない）。輪として取り除いた辺もたどる（ADR-86 (1)）。
        // content-visibility: hidden の use は参照先を描かない（pattern・feImage の href の先は描く。Chrome と同じ。単位 3 の
        // 8 回目のレビュー。filter の href は辺にしない：ADR-200 (4)）
        let hidden_use = cv_hidden && local == b"use";
        // filter の直下でない feImage（use などの参照の辺で入ったもの）は描かないので、どの辺もたどらない（参照先・塗り・
        // clip・mask・filter。M4 の単位 C3 のレビュー）
        if local == b"feImage" && !fe_child {
            continue;
        }
        for e in refs.of(i) {
            budget.spend(cost::OP_STEP)?;
            if e.kind == EDGE_HREF || e.kind == EDGE_TEXT || e.kind == EDGE_CLIP || (hidden_use && e.kind == EDGE_USE) {
                continue;
            }
            stack.push(edge_item(e))?;
        }
    }
    Ok(out)
}

/// 参照の辺の行き先の積み上げの印（参照の辺で入った印と、filter の並びの辺なら filter の並びの辺で入った印）。
fn edge_item(e: &crate::doc::refs::Edge) -> u64 {
    (u64::from(e.target) << 4) | 1 | if e.kind == EDGE_FILTER { 8 } else { 0 }
}

/// 節の印：どの文脈でも display: none・content-visibility: hidden、どれかの文脈で display: contents かそれを受け継ぎうる。
const FLAG_NONE: u8 = 1;
const FLAG_CV_HIDDEN: u8 = 2;
const FLAG_CONTENTS: u8 = 4;

/// display が contents か、contents を受け継ぎうる `inherit` か。
fn maybe_contents(
    specs: &[Specified],
    ids: [Option<u16>; 2],
    bufs: Bufs<'_>,
    budget: &Budget<'_>,
) -> Result<bool, Error> {
    let inherits = spec_of(specs, ids[0]).is_some_and(|s| s.wide == WIDE_INHERIT);
    Ok(inherits || read_word(specs, ids[0], b"contents", bufs, budget)?)
}

/// 指定の値の並びのプロパティ `id` の値が言葉 `word` か（`bufs` は入力・置き場・規則の並びの字）。
fn read_word(
    specs: &[Specified],
    id: Option<u16>,
    word: &[u8],
    bufs: Bufs<'_>,
    budget: &Budget<'_>,
) -> Result<bool, Error> {
    let Some(s) = spec_of(specs, id).filter(|s| s.wide == WIDE_NONE) else { return Ok(false) };
    Values::new(bufs.of(s.src), s.value, budget).eat_ident(word)
}

/// content-visibility: hidden が中身を隠すか（display: contents の g・use・入れ子の svg は箱を作らないので隠さない。walk と
/// 同じ。単位 B の 1 回目のレビュー）。
fn cv_effective(
    specs: &[Specified],
    local: &[u8],
    ids: [Option<u16>; 2],
    bufs: Bufs<'_>,
    budget: &Budget<'_>,
) -> Result<bool, Error> {
    if !read_word(specs, ids[1], b"hidden", bufs, budget)? {
        return Ok(false);
    }
    if !matches!(local, b"g" | b"use" | b"svg") {
        return Ok(true);
    }
    // display: inherit は親の contents を受け継ぎうるので、隠すとみなさない（安全側。単位 B の 2 回目のレビュー）
    Ok(!maybe_contents(specs, ids, bufs, budget)?)
}

/// 指定の値の並びが display: none か・content-visibility: hidden が中身を隠すか（`ids` は display・content-visibility）。
fn hidden_flags(
    specs: &[Specified],
    local: &[u8],
    ids: [Option<u16>; 2],
    bufs: Bufs<'_>,
    budget: &Budget<'_>,
) -> Result<(bool, bool), Error> {
    Ok((read_word(specs, ids[0], b"none", bufs, budget)?, cv_effective(specs, local, ids, bufs, budget)?))
}

/// 影の木があるとき、節ごとに「文書と、節の現れるどの影の木でも隠れる」印（なければ空）。
fn shadow_flags<'b>(
    doc: &XmlDoc,
    styles: &Styles,
    ids: [Option<u16>; 2],
    bufs: Bufs<'_>,
    budget: &'b Budget<'b>,
) -> Result<MVec<'b, u8>, Error> {
    let mut out: MVec<'b, u8> = MVec::new(budget);
    if styles.shadow.is_empty() {
        return Ok(out);
    }
    let n = doc.nodes.len();
    out.resize_to(n, 0)?;
    // 指定の値から探す手間は、写しのある文書だけ払う（ほかの文書の見積もりには入れていないので、中止の印だけを見る）
    let look = |specs: &[Specified]| {
        let units = cost::display_looks(specs.len());
        if styles.shadow.copied { budget.spend(units) } else { budget.unpaid(units.saturating_add(cost::HIDDEN_LOOK)) }
    };
    let mut sweep = Sweep::new(budget);
    for i in 0..n {
        budget.spend(cost::OP_STEP)?;
        sweep.advance(&styles.shadow, i as u32)?;
        look(styles.of(i as u32))?;
        let local = doc.node(i as u32).filter(|x| x.ns == NS_SVG).map_or(&[][..], |x| x.local.of(bufs.input));
        let (mut none, mut cv) = hidden_flags(styles.of(i as u32), local, ids, bufs, budget)?;
        let mut contents = maybe_contents(styles.of(i as u32), ids, bufs, budget)?;
        for &r in sweep.active() {
            styles.shadow.pay_context(budget)?;
            if styles.shadow.absent(r, i as u32) {
                continue;
            }
            let specs = styles.of_in(r, i as u32);
            look(specs)?;
            let (a, b) = hidden_flags(specs, local, ids, bufs, budget)?;
            none &= a;
            cv &= b;
            contents |= maybe_contents(specs, ids, bufs, budget)?;
        }
        if let Some(x) = out.get_mut(i) {
            *x = if none { FLAG_NONE } else { 0 }
                | if cv { FLAG_CV_HIDDEN } else { 0 }
                | if contents { FLAG_CONTENTS } else { 0 };
        }
    }
    Ok(out)
}

/// [`classify`]：一覧に入れない（href がない・空・外を指す・SVG の画像）。
const LISTED_NONE: u8 = 0;
/// [`classify`]：`#` で始まる href（image なら壊れた画像。ADR-174 (4)・ADR-180。feImage なら要素への辺で、一覧に入れない）。
const LISTED_HASH: u8 = 1;
/// [`classify`]：data: のラスターの画像（木を作る段が呼び手のデコーダで読む）。
const LISTED_DATA: u8 = 2;

/// 画像の種類を決め、要るもの（ラスターの画像のデコーダ・SVG の画像）に数えて、一覧に入れるかの種類（`LISTED_*`）を返す
/// （feImage の `#` の参照は要素への辺で数えるので、ここでは要るものにしない）。
fn classify(doc: &XmlDoc, input: &[u8], n: &xml::Node, out: &mut Needs, budget: &Budget<'_>) -> Result<u8, Error> {
    let Some(v) = image_href(doc, input, n, budget)? else { return Ok(LISTED_NONE) };
    let v = super::trim_ws(v, budget)?;
    // `#` の参照は要素への辺で数える（feImage）か、デコーダに渡さずに壊れた画像にする（image）
    if v.is_empty() {
        return Ok(LISTED_NONE);
    }
    if v.starts_with(b"#") {
        return Ok(LISTED_HASH);
    }
    let data = crate::image::data_url::is_data(v, budget)?;
    if data && crate::image::data_url::mime_is_svg(v, budget)? {
        out.svg_images = true;
    } else if data {
        out.raster_images = true;
        return Ok(LISTED_DATA);
    } else {
        // 外の画像：拡張子 .svg・.svgz は SVG の画像（`?`・`#` の前まで。読むバイトを払う）
        let mut meter = crate::xml::lex::ScanMeter::new(0, v.len());
        let mut end = v.len();
        for (k, &c) in v.iter().enumerate() {
            meter.pay(budget, k)?;
            if c == b'?' || c == b'#' {
                end = k;
                break;
            }
        }
        let path = v.get(..end).unwrap_or(&[]);
        let svg = path.len() >= 4
            && (path.get(path.len().saturating_sub(4)..).is_some_and(|e| e.eq_ignore_ascii_case(b".svg"))
                || path.get(path.len().saturating_sub(5)..).is_some_and(|e| e.eq_ignore_ascii_case(b".svgz")));
        if svg {
            out.svg_images = true;
        } else {
            out.raster_images = true;
        }
    }
    Ok(LISTED_NONE)
}

/// 画像の要素の href（`href` が `xlink:href` に勝つ。SVG 2）。
pub(crate) fn image_href<'a>(
    doc: &'a XmlDoc,
    input: &'a [u8],
    n: &xml::Node,
    budget: &Budget<'_>,
) -> Result<Option<&'a [u8]>, Error> {
    Ok(match doc.attr(input, n, NS_NONE, b"href", budget)? {
        Some(v) => Some(v),
        None => doc.attr(input, n, NS_XLINK, b"href", budget)?,
    })
}

fn budget_ref<'a>(b: &'a Budget<'_>) -> &'a Budget<'a> {
    b
}

#[cfg(test)]
mod tests;
