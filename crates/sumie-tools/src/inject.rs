//! Chrome への書体の注ぎ込み（m5-plan.md §1.7・§5.1）：`<?xml-stylesheet?>` の処理命令を根の要素の前に置いて、文書の要素と属性を
//! 変えずに、`@font-face`（data: の URL）と `-webkit-font-smoothing: antialiased`（macOS の字の太らせを切る。A8）を渡す。これで
//! sumie・resvg・Chrome を同じ書体で比べられる。
//!
//! 注ぎ込みに失敗すると Chrome は黙って別の書体で描くので、撮るたびに確かめの絵（[`Inject::canary`]）を同じ頁に並べ、書体ごとに
//! 「本当にその書体で描けたか」を見る：同じ字を、代わりの書体だけを変えて（Courier と Papyrus）2 度描く。2 つの絵が同じなら
//! その書体で描けている。違えば代わりの書体で描いている。
//!
//! この確かめが言うのは「注ぎ込んだ書体が、名前で使えるか」だけで、文書の字がその書体で描かれたかは言わない（それは
//! [`crate::gate_fonts`] が DOM で見る）。試しの字を持つ書体がシステムにもあって、代わりにそれが選ばれるとき（Noto Sans Batak・
//! Apple Braille など）は、見分けられないので誤りにする。
//!
//! 知っておくこと：Chrome は、ウェブの書体の AAT の表（`morx`・`kerx`・Apple の `kern`）を読まない。引用符のない総称
//! （`serif` など）には `@font-face` が効かない。名指しの書体がないとき・名指しの書体に字がないときは、ブラウザの設定と OS の
//! 言語で決まるシステムの書体で描く。だから文書の書体の指定を書き換えた写しを渡す（[`Inject::document`]）。

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::Path;

use harfrust::{FontRef, Tag};
use skrifa::MetadataProvider as _;
use skrifa::attribute::Style;
use skrifa::string::StringId;
use sumie_testkit::png_stored::base64;

use crate::font_rewrite::{Item, css_string, decode, rewrite};
use crate::image::Rgba;
use crate::oracle::{Chrome, FontFile, file_url};

/// 注ぎ込み方の版。写しの作り方か撮り方を変えたら上げる（前の回の絵を写しから使わないように、印に入れる）。
const VERSION: &str = "inject/4";

/// 確かめの升の大きさと、書体ごとの升の数（書体＋Courier・書体＋Papyrus・Courier だけ・Papyrus だけ）。
const CELL: u32 = 160;
const CELL_H: u32 = 48;
const CELLS: u32 = 4;

/// 注ぎ込む書体 1 つ。
#[derive(Debug, Clone)]
pub struct WebFace {
    /// 家の名前（名前の表の 16、なければ 1。英語。resvg の fontdb と同じ）
    pub family: String,
    pub post_script: String,
    /// 1 書体だけの sfnt（TTC は抜き出したもの）
    pub bytes: Vec<u8>,
    /// `@font-face` の太さ・傾き・幅の記述子
    pub descriptors: String,
    /// 書体の持つ字（cmap）
    chars: BTreeSet<char>,
    /// 確かめに描く字と、その書体を選ぶための書き方
    sample: String,
    style: String,
}

/// 注ぎ込むもの。
#[derive(Debug, Clone, Default)]
pub struct Inject {
    pub faces: Vec<WebFace>,
    /// 注ぎ込まずに名指しするシステムの書体（あることを同じ絵で確かめる）
    pub system: Vec<String>,
    pub antialiased: bool,
    /// 引用符のない総称を置き換える名前（`serif` → `Noto Serif` など）
    pub generics: Vec<(String, String)>,
    /// 代わりの書体の並び。書体の指定が 1 つもないときの書体で、書いてある並びの末にも足す
    pub fallback: Vec<String>,
    /// 注ぎ込む書体だけを使う：文書の並びから、ほかの名前（システムの書体に当たりうる）を外す
    pub only_faces: bool,
}

/// sfnt の `index` 番目の書体の表の一覧の位置。
fn face_offset(b: &[u8], index: u32) -> Option<usize> {
    let u32_at = |i: usize| Some(u32::from_be_bytes(b.get(i..i.checked_add(4)?)?.try_into().ok()?) as usize);
    if b.get(..4)? == b"ttcf" {
        if index as usize >= u32_at(8)? {
            return None;
        }
        u32_at(12 + 4 * index as usize)
    } else {
        (index == 0).then_some(0)
    }
}

/// 書体の入れ物から 1 書体だけの sfnt を作る（表の中身は変えない。Chrome の `@font-face` は TTC の番号を選べない）。
pub fn single_sfnt(b: &[u8], index: u32) -> Option<Vec<u8>> {
    let at = face_offset(b, index)?;
    let n = u16::from_be_bytes(b.get(at + 4..at + 6)?.try_into().ok()?) as usize;
    let mut out = b.get(at..at + 12)?.to_vec();
    out.resize(12 + 16 * n, 0);
    for i in 0..n {
        let rec = b.get(at + 12 + 16 * i..at + 28 + 16 * i)?;
        let get = |k: usize| u32::from_be_bytes([rec[k], rec[k + 1], rec[k + 2], rec[k + 3]]) as usize;
        let table = b.get(get(8)..get(8).checked_add(get(12))?)?;
        let to = out.len();
        out[12 + 16 * i..28 + 16 * i].copy_from_slice(rec);
        out[20 + 16 * i..24 + 16 * i].copy_from_slice(&u32::try_from(to).ok()?.to_be_bytes());
        out.extend_from_slice(table);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    Some(out)
}

/// 入れ物の中の書体の数。
pub fn face_count(b: &[u8]) -> u32 {
    match (b.get(..4), b.get(8..12)) {
        (Some(b"ttcf"), Some(n)) => u32::from_be_bytes([n[0], n[1], n[2], n[3]]),
        _ => 1,
    }
}

impl WebFace {
    /// 書体を読む（家の名前か、描ける字がなければ誤り）。
    pub fn new(bytes: &[u8], index: u32) -> Result<WebFace, String> {
        let bytes = single_sfnt(bytes, index).ok_or("書体の表の一覧が壊れている")?;
        let font = FontRef::new(&bytes).map_err(|e| format!("書体を読めない：{e}"))?;
        let name = |ids: &[StringId]| {
            ids.iter()
                .find_map(|id| font.localized_strings(*id).english_or_first().map(|s| s.chars().collect::<String>()))
        };
        let family = name(&[StringId::TYPOGRAPHIC_FAMILY_NAME, StringId::FAMILY_NAME]).ok_or("家の名前がない")?;
        let post_script = name(&[StringId::POSTSCRIPT_NAME]).unwrap_or_default();
        let a = font.attributes();
        let axis = |tag: &[u8; 4]| font.axes().get_by_tag(Tag::new(tag)).map(|x| (x.min_value(), x.max_value()));
        // CSS の太さは 1〜1000（軸の範囲が外なら切る）。幅は、名前のある値（50%〜200%）の外でも、軸の範囲をそのまま書く：`50%` から
        // 書くと `font-stretch: 30%` が軸の 30 でなく 50 で止まり、上も同じ
        let clamp = |(lo, hi): (f32, f32), min: f32, max: f32| (lo.max(min), hi.min(max));
        let weight = a.weight.value();
        let range = axis(b"wght").map(|r| clamp(r, 1.0, 1000.0)).filter(|(lo, hi)| lo < hi);
        let mut descriptors = match range {
            Some((lo, hi)) => format!("font-weight:{lo} {hi}"),
            None => format!("font-weight:{weight}"),
        };
        let slanted = !matches!(a.style, Style::Normal);
        // 傾きの軸を持つ書体には傾きを書かない：`normal` と書くと、Chrome は軸を動かさずに合成で傾ける（書かなければ、システムの
        // 書体と同じに `italic` で軸が動く）
        if axis(b"slnt").is_none() && axis(b"ital").is_none() {
            descriptors.push_str(if slanted { ";font-style:italic" } else { ";font-style:normal" });
        }
        let stretch = a.stretch.percentage();
        let _ = match axis(b"wdth").map(|(lo, hi)| (lo.max(1.0), hi)).filter(|(lo, hi)| lo < hi) {
            Some((lo, hi)) => write!(descriptors, ";font-stretch:{lo}% {hi}%"),
            None => write!(descriptors, ";font-stretch:{stretch}%"),
        };
        // 確かめに使う字：輪郭のある ASCII の英数字（なければ、書体の初めの輪郭のある字）
        let (map, metrics) = (
            font.charmap(),
            font.glyph_metrics(skrifa::instance::Size::unscaled(), skrifa::instance::LocationRef::default()),
        );
        let inked = |c: char| {
            map.map(c).and_then(|g| metrics.bounds(g)).is_some_and(|b| b.x_max > b.x_min && b.y_max > b.y_min)
        };
        let mut sample: String = "Hag5&Rx".chars().filter(|c| *c != '&' && inked(*c)).take(4).collect();
        if sample.is_empty() {
            sample = map
                .mappings()
                .filter_map(|(c, _)| char::from_u32(c))
                .find(|c| inked(*c))
                .ok_or("描ける字がない")?
                .to_string();
        }
        let style = format!(
            "font-weight:{weight};font-style:{};font-stretch:{stretch}%",
            if slanted { "italic" } else { "normal" }
        );
        let chars = map.mappings().filter_map(|(c, _)| char::from_u32(c)).collect();
        Ok(WebFace { family, post_script, bytes, descriptors, chars, sample, style })
    }

    /// 空白のほかの字を、全部この書体が持つか。
    pub fn has_all(&self, text: &str) -> bool {
        text.chars().all(|c| c.is_ascii_whitespace() || self.chars.contains(&c))
    }

    /// 試験用：名前と字だけの書体。
    #[cfg(test)]
    pub fn for_test(family: &str, chars: &str) -> WebFace {
        WebFace {
            family: family.into(),
            post_script: family.into(),
            bytes: family.into(),
            descriptors: String::new(),
            chars: chars.chars().collect(),
            sample: "a".into(),
            style: String::new(),
        }
    }

    /// `@font-face` の規則。
    pub fn css(&self) -> String {
        format!(
            "@font-face{{font-family:{};src:url(data:font/ttf;base64,{});{}}}",
            css_string(&self.family),
            base64(&self.bytes),
            self.descriptors
        )
    }
}

/// 読んだファイルの書体のすべて（渡した順、TTC は番号の順。resvg に渡す順と同じ）。
pub fn faces_from(files: &[FontFile]) -> Result<Vec<WebFace>, String> {
    let mut out = Vec::new();
    for (p, b) in files {
        for i in 0..face_count(b) {
            out.push(WebFace::new(b, i).map_err(|e| format!("{}（{i}）：{e}", p.display()))?);
        }
    }
    Ok(out)
}

/// DOCTYPE の終わり（引用符・内部の宣言（[ … ]）・その中のコメントと処理命令を飛ばす）。`at` は `<!` の位置。
pub fn doctype_end(svg: &[u8], at: usize) -> Result<usize, String> {
    let find = |from: usize, pat: &[u8]| {
        svg.get(from..).and_then(|s| s.windows(pat.len()).position(|w| w == pat)).map(|i| from + i + pat.len())
    };
    let (mut j, mut depth) = (at + 2, 0i32);
    loop {
        match svg.get(j).ok_or("DOCTYPE が閉じない")? {
            q @ (b'"' | b'\'') => j = find(j + 1, &[*q]).ok_or("DOCTYPE の引用符が閉じない")?,
            b'<' if svg[j..].starts_with(b"<!--") => j = find(j + 4, b"-->").ok_or("コメントが閉じない")?,
            b'<' if svg[j..].starts_with(b"<?") => j = find(j + 2, b"?>").ok_or("処理命令が閉じない")?,
            b'[' => (j, depth) = (j + 1, depth + 1),
            b']' => (j, depth) = (j + 1, depth - 1),
            b'>' if depth == 0 => return Ok(j + 1),
            _ => j += 1,
        }
    }
}

/// 根の要素の始まりの位置（XML 宣言・コメント・処理命令・DOCTYPE のあと）。UTF-8 でない文書は誤り。
fn root_at(svg: &[u8]) -> Result<usize, String> {
    if svg.starts_with(&[0xff, 0xfe]) || svg.starts_with(&[0xfe, 0xff]) {
        return Err("UTF-16 の文書には注ぎ込めない".into());
    }
    let find = |from: usize, pat: &[u8]| {
        svg.get(from..).and_then(|s| s.windows(pat.len()).position(|w| w == pat)).map(|i| from + i + pat.len())
    };
    let mut i = 0;
    loop {
        i += svg.get(i..).and_then(|s| s.iter().position(|b| *b == b'<')).ok_or("根の要素がない")?;
        let rest = &svg[i..];
        i = if rest.starts_with(b"<!--") {
            find(i + 4, b"-->").ok_or("コメントが閉じない")?
        } else if rest.starts_with(b"<?") {
            find(i + 2, b"?>").ok_or("処理命令が閉じない")?
        } else if rest.starts_with(b"<!") {
            doctype_end(svg, i)?
        } else {
            return Ok(i);
        };
    }
}

impl Inject {
    fn css(&self) -> String {
        let mut css: String = self.faces.iter().map(WebFace::css).collect();
        if self.antialiased {
            css.push_str(":root{-webkit-font-smoothing:antialiased}");
        }
        if !self.fallback.is_empty() {
            // 根の要素の属性は CSS のどの規則よりも弱いので、属性があれば当てない。`:where` は文書の `<style>` に負ける
            let list: Vec<String> = self.fallback.iter().map(|f| css_string(f)).collect();
            let _ = write!(css, ":where(:root:not([font-family])){{font-family:{}}}", list.join(","));
        }
        css
    }

    /// 注ぎ込む中身の印（写しの鍵に入れる。注ぎ込み方の版・書体のバイト列・記述子・太らせ・総称・代わりの並びのどれが
    /// 変わっても変わる）。
    pub fn mark(&self) -> String {
        let mut h = blake3::Hasher::new();
        h.update(VERSION.as_bytes());
        h.update(self.css().as_bytes());
        for (from, to) in &self.generics {
            h.update(format!("\0{from}\0{to}").as_bytes());
        }
        h.update(&[0, u8::from(self.only_faces)]);
        h.finalize().to_hex()[..16].to_string()
    }

    /// 文書の写しと、それに注ぎ込むもの：書体の指定の総称を名前に替え、並びの末に代わりの書体を足し、処理命令を置く。
    ///
    /// `only_faces` なら、代わりの並びのうち文書の字に要る分（字ごとに、その字を持つ初めの書体）と、名指しの書体だけを注ぎ込む
    /// （渡した書体の全部を並べたのと同じ絵になり、写しが小さい）。
    pub fn document(&self, svg: &[u8]) -> Result<(Vec<u8>, Inject), String> {
        if self.generics.is_empty() && self.fallback.is_empty() && !self.only_faces {
            return Ok((self.insert(svg)?, self.clone()));
        }
        let text = std::str::from_utf8(svg).map_err(|_| "UTF-8 でない文書には注ぎ込めない")?;
        let same = |a: &str, b: &str| a.to_lowercase() == b.to_lowercase();
        let has = |family: &str, c: char| self.faces.iter().any(|f| same(&f.family, family) && f.chars.contains(&c));
        let fallback: Vec<String> = if self.only_faces {
            // 字面の字のすべて（参照は 1 つずつ解く）と、その大文字と小文字（`text-transform`・小型の大文字）。要らない字（要素の
            // 名前など）も数える
            let mut chars: BTreeSet<char> = text.chars().collect();
            for r in text.split('&').skip(1).filter_map(|r| r.split_once(';')) {
                chars.extend(decode(&format!("&{};", r.0)).iter().flat_map(|s| s.chars().collect::<Vec<_>>()));
            }
            let cases: Vec<char> = chars.iter().flat_map(|c| c.to_uppercase().chain(c.to_lowercase())).collect();
            chars.extend(cases);
            let first: BTreeSet<usize> =
                chars.iter().filter_map(|c| self.fallback.iter().position(|f| has(f, *c))).chain([0]).collect();
            first.iter().filter_map(|i| self.fallback.get(*i).cloned()).collect()
        } else {
            self.fallback.clone()
        };
        let mut named: Vec<String> = fallback.clone();
        let mut map = |item: &Item| {
            let (name, bare) = match item {
                Item::Bare(n) => (n, true),
                Item::Quoted(n) => (n, false),
                Item::Other(o) => return Some(o.clone()),
            };
            let generic = self.generics.iter().find(|(g, _)| bare && g.eq_ignore_ascii_case(name)).map(|(_, to)| to);
            let to = generic.unwrap_or(name);
            if self.only_faces && !self.faces.iter().any(|f| same(&f.family, to)) {
                return None;
            }
            named.push(to.clone());
            // 1 語の名前は、置き換えない総称（`system-ui` など）かもしれない：引用符を付けると総称でなくなる
            let word = bare && name.chars().all(|c| c.is_ascii_alphabetic() || c == '-');
            Some(if word && generic.is_none() && !self.only_faces { name.clone() } else { css_string(to) })
        };
        let text = rewrite(text, &mut map, &fallback)?;
        // `var()` の先や、読まずに残した所の名前のために、字面に出てくる書体も残す
        let lower = text.to_lowercase();
        let used = |f: &WebFace| named.iter().any(|n| same(n, &f.family)) || lower.contains(&f.family.to_lowercase());
        let faces = self.faces.iter().filter(|f| used(f)).cloned().collect();
        let inject = Inject { faces, fallback, ..self.clone() };
        Ok((inject.insert(text.as_bytes())?, inject))
    }

    /// 処理命令を根の要素の前に置いた写し（文書の書体の指定は替えない）。
    pub fn insert(&self, svg: &[u8]) -> Result<Vec<u8>, String> {
        let css = self.css();
        if css.is_empty() {
            return Ok(svg.to_vec());
        }
        let at = root_at(svg)?;
        let pi =
            format!("<?xml-stylesheet type=\"text/css\" href=\"data:text/css;base64,{}\"?>", base64(css.as_bytes()));
        Ok([&svg[..at], pi.as_bytes(), &svg[at..]].concat())
    }

    /// 確かめの絵（書体ごとに 1 行・4 升）。確かめるものがなければ `None`。
    fn canary(&self) -> Option<(String, u32)> {
        let rows: Vec<(&str, &str, &str)> = self
            .faces
            .iter()
            .map(|f| (f.family.as_str(), f.sample.as_str(), f.style.as_str()))
            .chain(self.system.iter().map(|n| (n.as_str(), "Hag5", "")))
            .collect();
        if rows.is_empty() {
            return None;
        }
        let h = CELL_H * rows.len() as u32;
        let mut s = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}\" height=\"{h}\">", CELL * CELLS);
        for (i, (family, sample, style)) in rows.iter().enumerate() {
            let family = css_string(family);
            for (k, list) in
                [format!("{family},Courier"), format!("{family},Papyrus"), "Courier".into(), "Papyrus".into()]
                    .iter()
                    .enumerate()
            {
                let _ = write!(
                    s,
                    "<text x=\"{}\" y=\"{}\" font-size=\"32\" style=\"font-family:{list};{style}\">{sample}</text>",
                    k as u32 * CELL + 8,
                    i as u32 * CELL_H + 34
                );
            }
        }
        s.push_str("</svg>");
        Some((s, h))
    }

    /// 確かめの絵を読む。描けていない書体があれば、その名前を並べた誤り。
    fn check(&self, img: &Rgba) -> Result<(), String> {
        let names =
            self.faces.iter().map(|f| format!("{}（{}）", f.family, f.post_script)).chain(self.system.iter().cloned());
        let mut bad = Vec::new();
        for (i, name) in names.enumerate() {
            let y0 = i as u32 * CELL_H;
            let cell = |k: u32| -> Vec<&[u8]> {
                (y0..y0 + CELL_H)
                    .map(|y| {
                        let from = (y * img.w + k * CELL) as usize * 4;
                        &img.px[from..from + CELL as usize * 4]
                    })
                    .collect()
            };
            let ink = |k: u32| cell(k).iter().any(|r| r.iter().any(|b| *b != 0));
            // 確かめの相手（Courier と Papyrus）が同じ絵なら、この確かめは何も言えない。書体に ASCII の字がなければ、相手は
            // どちらも同じ代わりの書体になるので、書体の絵と相手の絵が違うことを見る
            let ok = ink(0) && if cell(2) != cell(3) { cell(0) == cell(1) } else { cell(0) != cell(2) };
            if !ok {
                bad.push(name);
            }
        }
        if bad.is_empty() {
            Ok(())
        } else {
            Err(format!("Chrome が注ぎ込んだ書体で描いていない：{}", bad.join("・")))
        }
    }
}

/// 撮る 1 枚：SVG（注ぎ込んだあとのバイト列）・切り出す大きさ・CSS の大きさ。
pub struct Shot {
    pub svg: Vec<u8>,
    pub px: (u32, u32),
    pub css: (f32, f32),
}

impl Chrome {
    /// 1 枚を撮り、同じ頁で注ぎ込みを確かめる。文書は [`Chrome::render`] と同じ置き方（左上・層に分けない）で、確かめの絵は
    /// その下に、自分の合成の層で置く。返すのは絵と撮った回数。
    ///
    /// 1 つの Chrome では 1 枚しか撮らない：Chrome は、組んだ字の並びや大きさで形の変わる書体を文書をまたいで覚えていて、前の
    /// 文書しだいで絵が変わる（`text-spacing-trim` の値の違う同じ文など）。
    pub fn render_injected(&self, shot: &Shot, inject: &Inject, work: &Path) -> Result<(Rgba, u32), String> {
        std::fs::create_dir_all(work).map_err(|e| e.to_string())?;
        let work = work.canonicalize().map_err(|e| format!("{}：{e}", work.display()))?;
        let img = |name: &str, svg: &[u8], css: (f32, f32), style: &str| -> Result<String, String> {
            let file = work.join(name);
            std::fs::write(&file, svg).map_err(|e| e.to_string())?;
            Ok(format!(
                "<img src=\"{}\" style=\"width:{}px;height:{}px{style}\" onerror=\"this.style.display='none';\
                 document.documentElement.style.background='rgb(255,0,255)'\">",
                file_url(&file),
                css.0,
                css.1
            ))
        };
        let (w, h) = shot.px;
        let mut body = img("shot.svg", &shot.svg, shot.css, "")?;
        let canary = inject.canary();
        let (cw, top) = (CELL * CELLS, h + 8);
        let (mut width, mut height) = (w.saturating_add(1).max(800), h.saturating_add(1).max(600));
        if let Some((svg, ch)) = &canary {
            let style = format!(";top:{top}px;will-change:transform");
            body += &img("canary.svg", &inject.insert(svg.as_bytes())?, (cw as f32, *ch as f32), &style)?;
            (width, height) = (width.max(cw + 1), height.max(top + ch + 1));
        }
        let html = work.join("page.html");
        let page = format!(
            "<!doctype html><html><head><meta charset=\"utf-8\"><style>html,body{{margin:0;padding:0;background:transparent;\
             overflow:hidden}}img{{display:block;position:absolute;left:0;top:0}}</style></head><body>{body}</body></html>"
        );
        std::fs::write(&html, page).map_err(|e| e.to_string())?;
        let (full, attempts) = self.shoot(&html, width, height, &work)?;
        if let Some((_, ch)) = canary {
            inject.check(&full.crop_at(0, top, cw, ch))?;
        }
        Ok((full.crop(w, h), attempts))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_root_element() {
        let at = |s: &str| root_at(s.as_bytes()).map(|i| s[i..].chars().take(4).collect::<String>());
        assert_eq!(at("<svg/>").unwrap(), "<svg");
        assert_eq!(at("\u{feff}<?xml version=\"1.0\"?>\n<!-- <svg> --> <svg/>").unwrap(), "<svg");
        let dtd = "<!DOCTYPE svg PUBLIC \"a>b\" 'c' [<!ENTITY x \"]>\"><!-- ]> \" --><?p ]>?>]>\n<svg/>";
        assert_eq!(at(dtd).unwrap(), "<svg");
        for bad in ["", "<!-- <svg/>", "<!DOCTYPE svg [ <svg/>", "\u{feff}"] {
            assert!(at(bad).is_err(), "{bad}");
        }
        assert!(root_at(&[0xff, 0xfe, b'<', 0]).is_err());
    }

    /// 傾きの軸を持つ書体には傾きを書かず、幅の下を切らない（書くと Chrome が軸を動かさない・50% で止まる）。
    #[test]
    fn descriptors_let_the_axes_move() {
        let face = |name: &str| {
            let bytes = std::fs::read(crate::corpus::workspace_root().join("tests/fonts/resvg").join(name)).unwrap();
            WebFace::new(&bytes, 0).unwrap().descriptors
        };
        assert_eq!(face("RobotoFlex.subset.ttf"), "font-weight:100 1000;font-stretch:25% 151%");
        assert_eq!(face("NotoSans-Italic.ttf"), "font-weight:400;font-style:italic;font-stretch:100%");
        assert_eq!(face("NotoSans-Bold.ttf"), "font-weight:700;font-style:normal;font-stretch:100%");
    }

    #[test]
    fn puts_the_instruction_before_the_root() {
        let inj = Inject { antialiased: true, ..Inject::default() };
        let out = String::from_utf8(inj.document(b"<?xml version=\"1.0\"?><svg/>").unwrap().0).unwrap();
        assert!(
            out.starts_with("<?xml version=\"1.0\"?><?xml-stylesheet type=\"text/css\" href=\"data:text/css;base64,")
        );
        assert!(out.ends_with("\"?><svg/>"));
        assert_eq!(Inject::default().document(b"<svg/>").unwrap().0, b"<svg/>");
        assert_ne!(inj.mark(), Inject::default().mark());
    }

    /// 書き換えた文書（処理命令は除く）と、注ぎ込む書体と代わりの並び。
    fn doc(inj: &Inject, s: &str) -> (String, Vec<String>, Vec<String>) {
        let (out, used) = inj.document(s.as_bytes()).unwrap();
        let out = String::from_utf8(out).unwrap();
        let out = out[out.find("?>").map_or(0, |i| i + 2)..].replace("&apos;", "'");
        (out, used.faces.iter().map(|f| f.family.clone()).collect(), used.fallback)
    }

    #[test]
    fn only_the_given_faces_are_used() {
        let inj = Inject {
            faces: vec![
                WebFace::for_test("Base", "abcdefghijklmnopqrstuvwxyz"),
                WebFace::for_test("Wide", "a漢"),
                WebFace::for_test("Kana", "漢あ"),
                WebFace::for_test("Extra", "a"),
            ],
            generics: vec![("serif".into(), "Base".into())],
            fallback: vec!["Base".into(), "Wide".into(), "Kana".into(), "Extra".into()],
            only_faces: true,
            ..Inject::default()
        };
        // 名指しの書体は残り、ない名前・システムの書体・ほかの総称は外れる
        let (s, faces, _) = doc(&inj, "<svg font-family=\"extra, Times, system-ui, 'serif', serif\"/>");
        assert_eq!(s, "<svg font-family=\"'extra','Base','Base'\"/>");
        assert_eq!(faces, ["Base", "Extra"]);
        // 代わりの並びは、字ごとにその字を持つ初めの書体（順は並びのまま。参照で書いた字も数える）
        assert_eq!(doc(&inj, "<svg font-family=\"No\">漢</svg>").2, ["Base", "Wide"]);
        assert_eq!(doc(&inj, "<svg>&#x3042;</svg>").2, ["Base", "Kana"]);
        assert_eq!(doc(&inj, "<svg>&f;&#x6f22;あ</svg>").1, ["Base", "Wide", "Kana"]);
    }

    #[test]
    fn system_fonts_keep_their_names() {
        let inj = Inject {
            generics: vec![("serif".into(), "Times".into())],
            fallback: vec!["Times".into(), "Hira".into()],
            ..Inject::default()
        };
        let s = doc(&inj, "<svg font-family=\"Foo Bar, 'A', system-ui, serif\"/>").0;
        assert_eq!(s, "<svg font-family=\"'Foo Bar','A',system-ui,'Times','Times','Hira'\"/>");
        assert!(inj.document(&[b'<', 0xff]).is_err());
    }

    #[test]
    fn extracts_one_face_from_a_collection() {
        // 2 書体の入れ物：表は 1 つずつ（中身は 5 バイト）
        let mut b = b"ttcf\0\x01\0\0\0\0\0\x02".to_vec();
        let (d0, d1) = (20usize, 48usize);
        b.extend_from_slice(&(d0 as u32).to_be_bytes());
        b.extend_from_slice(&(d1 as u32).to_be_bytes());
        for (tag, at) in [(b"aaaa", 76u32), (b"bbbb", 81)] {
            b.extend_from_slice(b"\0\x01\0\0\0\x01\0\0\0\0\0\0");
            b.extend_from_slice(tag);
            b.extend_from_slice(&7u32.to_be_bytes());
            b.extend_from_slice(&at.to_be_bytes());
            b.extend_from_slice(&5u32.to_be_bytes());
        }
        b.extend_from_slice(b"ONE..TWO..");
        assert_eq!(face_count(&b), 2);
        let one = single_sfnt(&b, 1).unwrap();
        assert_eq!(&one[12..16], b"bbbb");
        assert_eq!(&one[20..24], &28u32.to_be_bytes());
        assert_eq!(&one[28..], b"TWO..\0\0\0");
        // 1 書体の sfnt はそのまま読め、もう一度抜き出しても同じ
        assert_eq!(face_count(&one), 1);
        assert_eq!(single_sfnt(&one, 0).unwrap(), one);
        assert!(single_sfnt(&b, 2).is_none() && single_sfnt(&one, 1).is_none() && single_sfnt(b"x", 0).is_none());
    }

    #[test]
    fn the_check_sees_a_missing_font() {
        let inj = Inject { system: vec!["X".into()], ..Inject::default() };
        let cells = |c: [u8; 4]| {
            let mut img = Rgba::transparent(CELL * CELLS, CELL_H);
            for (k, v) in c.iter().enumerate() {
                img.px[k * CELL as usize * 4] = *v;
            }
            inj.check(&img).is_ok()
        };
        assert!(cells([1, 1, 2, 3])); // 書体で描けた
        assert!(!cells([2, 3, 2, 3])); // 代わりの書体で描いた
        assert!(!cells([0, 0, 2, 3])); // 何も描いていない
        assert!(cells([1, 1, 2, 2]) && !cells([2, 2, 2, 2])); // 相手が同じ代わりの書体
    }

    /// 確かめの絵を並べても、文書の絵は 1 枚だけで撮ったもの（[`Chrome::render`]）と画素まで同じ。
    #[test]
    #[ignore = "Chrome が要る。数分かかる"]
    fn the_canary_does_not_change_the_picture() {
        let chrome = Chrome::find().unwrap();
        let resvg = crate::oracle::Resvg::new(&crate::oracle::Fonts::None);
        let mut files: Vec<_> = ["m3", "m4", "m5-probe"]
            .iter()
            .flat_map(|d| std::fs::read_dir(crate::corpus::workspace_root().join("tests/svg").join(d)).unwrap())
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|x| x == "svg"))
            .collect();
        files.sort();
        let inject = Inject { system: vec!["Times".into()], ..Inject::default() };
        let work = std::env::temp_dir().join(format!("sumie-canary-{}", std::process::id()));
        let same = crate::chrome_dom::in_parallel(files.len(), &work, |i, work| {
            let svg = std::fs::read(&files[i]).map_err(|e| e.to_string())?;
            let Ok(tree) = resvg.tree(&svg) else { return Ok(true) };
            let (px, css) = (crate::oracle::Resvg::size(&tree), crate::oracle::Resvg::css_size(&tree));
            let alone = chrome.render(&files[i], px.0, px.1, css, work).map(|x| x.0);
            Ok(alone == chrome.render_injected(&Shot { svg, px, css }, &inject, work).map(|x| x.0))
        })
        .unwrap();
        let _ = std::fs::remove_dir_all(&work);
        let bad: Vec<_> = files.iter().zip(&same).filter(|(_, s)| !**s).map(|(f, _)| f).collect();
        assert!(files.len() > 100 && bad.is_empty(), "{} 件のうち {bad:?}", files.len());
    }

    /// Chrome のある macOS で手で回す：`cargo test -p sumie-tools -- --ignored injects_fonts`。STIX Two Text を注ぎ込んだ絵が、
    /// システムの書体を名指しした絵と画素まで同じ。壊した書体は誤りになる。
    #[test]
    #[ignore]
    fn injects_fonts_into_chrome() {
        let chrome = Chrome::find().unwrap();
        let bytes = std::fs::read("/System/Library/Fonts/Supplemental/STIXTwoText.ttf").unwrap();
        let mut face = WebFace::new(&bytes, 0).unwrap();
        assert_eq!(face.family, "STIX Two Text");
        face.family = "Injected".into();
        let svg = |f: &str| {
            format!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"400\" height=\"50\"><text x=\"8\" y=\"36\" font-size=\"32\" font-family=\"{f}\">Hamburg first</text></svg>"
            )
        };
        let inj =
            Inject { faces: vec![face], system: vec!["STIX Two Text".into()], antialiased: true, ..Inject::default() };
        let dir = std::env::temp_dir().join(format!("sumie-inject-{}", std::process::id()));
        let draw = |f: &str, inj: &Inject| {
            let shot = Shot { svg: inj.insert(svg(f).as_bytes()).unwrap(), px: (400, 50), css: (400.0, 50.0) };
            chrome.render_injected(&shot, inj, &dir).map(|x| x.0)
        };
        let img = ["Injected", "STIX Two Text", "Times"].map(|f| draw(f, &inj).unwrap());
        assert!(img[0] == img[1] && img[0] != img[2]);
        let mut broken = inj.clone();
        broken.faces[0].bytes[40..400].fill(0xff);
        broken.system.push("No Such Font".into());
        let e = draw("Injected", &broken).unwrap_err();
        assert!(
            e.contains("Injected（STIXTwoText") && e.contains("No Such Font") && !e.contains("STIX Two Text"),
            "{e}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
