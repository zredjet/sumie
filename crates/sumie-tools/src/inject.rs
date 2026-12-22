//! Chrome への書体の注ぎ込み（m5-plan.md §1.7・§5.1）：`<?xml-stylesheet?>` の処理命令を根の要素の前に置いて、文書の要素と属性を
//! 変えずに、`@font-face`（data: の URL）と `-webkit-font-smoothing: antialiased`（macOS の字の太らせを切る。A8）を渡す。これで
//! sumie・resvg・Chrome を同じ書体で比べられる。
//!
//! 注ぎ込みに失敗すると Chrome は黙って別の書体で描くので、撮るたびに確かめの絵（[`Inject::canary`]）を同じ頁に並べ、書体ごとに
//! 「本当にその書体で描けたか」を見る：同じ字を、代わりの書体だけを変えて（Courier と Papyrus）2 度描く。2 つの絵が同じなら
//! その書体で描けている。違えば代わりの書体で描いている。
//!
//! 知っておくこと：Chrome は、ウェブの書体の AAT の表（`morx`・`kerx`・Apple の `kern`）を読まない。引用符のない総称
//! （`serif` など）には `@font-face` が効かない（[`Inject::rename`] で名前に替える）。

use std::fmt::Write as _;
use std::path::Path;

use harfrust::{FontRef, Tag};
use skrifa::MetadataProvider as _;
use skrifa::attribute::Style;
use skrifa::string::StringId;
use sumie_testkit::png_stored::base64;

use crate::image::Rgba;
use crate::oracle::{Chrome, FontFile, file_url};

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
    /// 書体の指定が 1 つもないときの書体（文書のどの指定よりも弱い）
    pub default_family: Option<String>,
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
        // CSS の太さは 1〜1000、幅は % （軸の範囲が外なら切る）
        let clamp = |(lo, hi): (f32, f32), min: f32, max: f32| (lo.max(min), hi.min(max));
        let weight = a.weight.value();
        let range = axis(b"wght").map(|r| clamp(r, 1.0, 1000.0)).filter(|(lo, hi)| lo < hi);
        let mut descriptors = match range {
            Some((lo, hi)) => format!("font-weight:{lo} {hi}"),
            None => format!("font-weight:{weight}"),
        };
        let slanted = !matches!(a.style, Style::Normal);
        descriptors.push_str(if slanted { ";font-style:italic" } else { ";font-style:normal" });
        let stretch = a.stretch.percentage();
        let _ = match axis(b"wdth").map(|r| clamp(r, 50.0, 200.0)).filter(|(lo, hi)| lo < hi) {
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
        Ok(WebFace { family, post_script, bytes, descriptors, sample, style })
    }

    fn css(&self) -> String {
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

/// CSS の文字列（引用符つき）。
fn css_string(s: &str) -> String {
    let mut o = String::from("'");
    for c in s.chars() {
        if matches!(c, '\'' | '\\' | '<' | '&') || (c as u32) < 0x20 {
            let _ = write!(o, "\\{:x} ", c as u32);
        } else {
            o.push(c);
        }
    }
    o.push('\'');
    o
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
            // DOCTYPE：引用符・内部の宣言（[ … ]）・その中のコメントと処理命令を飛ばす
            let (mut j, mut depth) = (i + 2, 0i32);
            loop {
                match svg.get(j).ok_or("DOCTYPE が閉じない")? {
                    q @ (b'"' | b'\'') => j = find(j + 1, &[*q]).ok_or("DOCTYPE の引用符が閉じない")?,
                    b'<' if svg[j..].starts_with(b"<!--") => j = find(j + 4, b"-->").ok_or("コメントが閉じない")?,
                    b'<' if svg[j..].starts_with(b"<?") => j = find(j + 2, b"?>").ok_or("処理命令が閉じない")?,
                    b'[' => (j, depth) = (j + 1, depth + 1),
                    b']' => (j, depth) = (j + 1, depth - 1),
                    b'>' if depth == 0 => break j + 1,
                    _ => j += 1,
                }
            }
        } else {
            return Ok(i);
        };
    }
}

impl Inject {
    /// 文書の字面に家の名前が出てくる書体だけにする（写しを小さくする。名前は大文字と小文字を区別しない）。置き換える総称の
    /// 名前と、指定がないときの書体も残す。
    pub fn only_named_in(&self, svg: &[u8]) -> Inject {
        let text = String::from_utf8_lossy(svg).to_lowercase();
        let used = |f: &str| {
            let f = f.to_lowercase();
            text.contains(&f)
                || self.generics.iter().map(|(_, to)| to).chain(&self.default_family).any(|to| to.to_lowercase() == f)
        };
        Inject { faces: self.faces.iter().filter(|f| used(&f.family)).cloned().collect(), ..self.clone() }
    }

    fn css(&self) -> String {
        let mut css: String = self.faces.iter().map(WebFace::css).collect();
        if self.antialiased {
            css.push_str(":root{-webkit-font-smoothing:antialiased}");
        }
        if let Some(f) = &self.default_family {
            // 根の要素の属性は CSS のどの規則よりも弱いので、属性があれば当てない。`:where` は文書の `<style>` に負ける
            let _ = write!(css, ":where(:root:not([font-family])){{font-family:{}}}", css_string(f));
        }
        css
    }

    /// 注ぎ込む中身の印（写しの鍵に入れる。書体のバイト列・記述子・太らせ・総称の置き換えのどれが変わっても変わる）。
    pub fn mark(&self) -> String {
        let mut h = blake3::Hasher::new();
        h.update(self.css().as_bytes());
        for (from, to) in &self.generics {
            h.update(format!("\0{from}\0{to}").as_bytes());
        }
        h.finalize().to_hex()[..16].to_string()
    }

    /// 引用符のない総称を名前に替える（`font-family` の属性と CSS の宣言の値の中だけ）。
    fn rename(&self, svg: &[u8]) -> Vec<u8> {
        if self.generics.is_empty() {
            return svg.to_vec();
        }
        let key = b"font-family";
        let (mut out, mut i) = (Vec::with_capacity(svg.len()), 0);
        while let Some(at) = svg[i..].windows(key.len()).position(|w| w.eq_ignore_ascii_case(key)) {
            let mut j = i + at + key.len();
            while svg.get(j).is_some_and(u8::is_ascii_whitespace) {
                j += 1;
            }
            let Some(sep @ (b'=' | b':')) = svg.get(j).copied() else {
                out.extend_from_slice(&svg[i..j]);
                i = j;
                continue;
            };
            j += 1;
            while svg.get(j).is_some_and(u8::is_ascii_whitespace) {
                j += 1;
            }
            let quote = (sep == b'=').then(|| svg.get(j).copied()).flatten();
            j += usize::from(quote.is_some());
            let end = svg[j..]
                .iter()
                .position(|b| match quote {
                    Some(q) => *b == q,
                    None => b";}<\"".contains(b),
                })
                .map_or(svg.len(), |n| j + n);
            out.extend_from_slice(&svg[i..j]);
            let value = String::from_utf8_lossy(&svg[j..end]);
            // 属性の引用符と違う引用符を使う
            let q = if quote == Some(b'\'') { '"' } else { '\'' };
            let parts: Vec<String> = value
                .split(',')
                .map(|p| match self.generics.iter().find(|(g, _)| p.trim().eq_ignore_ascii_case(g)) {
                    Some((_, to)) => format!("{q}{to}{q}"),
                    None => p.to_string(),
                })
                .collect();
            out.extend_from_slice(parts.join(",").as_bytes());
            i = end;
        }
        out.extend_from_slice(&svg[i..]);
        out
    }

    /// 処理命令を根の要素の前に置いた写し。
    pub fn apply(&self, svg: &[u8]) -> Result<Vec<u8>, String> {
        let svg = self.rename(svg);
        let css = self.css();
        if css.is_empty() {
            return Ok(svg);
        }
        let at = root_at(&svg)?;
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
    /// 何枚かを 1 つの頁に縦に並べて撮る（1 枚ずつ自分の合成の層に置くので、1 枚で撮ったものと同じ絵になる）。同じ頁で、注ぎ込みを
    /// 確かめる。返すのは、渡した順の絵と撮った回数。
    pub fn render_injected(&self, shots: &[Shot], inject: &Inject, work: &Path) -> Result<(Vec<Rgba>, u32), String> {
        std::fs::create_dir_all(work).map_err(|e| e.to_string())?;
        let work = work.canonicalize().map_err(|e| format!("{}：{e}", work.display()))?;
        let mut body = String::new();
        let mut tops = Vec::new();
        let (mut y, mut width) = (0u32, 800u32);
        let mut place = |name: String, svg: &[u8], (w, h): (u32, u32), css: (f32, f32)| -> Result<(), String> {
            let file = work.join(&name);
            std::fs::write(&file, svg).map_err(|e| e.to_string())?;
            let _ = write!(
                body,
                "<img src=\"{}\" style=\"top:{y}px;width:{}px;height:{}px\" onerror=\"this.style.display='none';\
                 document.documentElement.style.background='rgb(255,0,255)'\">",
                file_url(&file),
                css.0,
                css.1
            );
            tops.push((y, w, h));
            y += h + 8;
            width = width.max(w + 1);
            Ok(())
        };
        for (i, s) in shots.iter().enumerate() {
            place(format!("shot-{i}.svg"), &s.svg, s.px, s.css)?;
        }
        let canary = inject.canary();
        if let Some((svg, h)) = &canary {
            let w = CELL * CELLS;
            place("canary.svg".into(), &inject.apply(svg.as_bytes())?, (w, *h), (w as f32, *h as f32))?;
        }
        let html = work.join("page.html");
        let page = format!(
            "<!doctype html><html><head><meta charset=\"utf-8\"><style>html,body{{margin:0;padding:0;background:transparent;\
             overflow:hidden}}img{{display:block;position:absolute;left:0;will-change:transform}}</style></head>\
             <body>{body}</body></html>"
        );
        std::fs::write(&html, page).map_err(|e| e.to_string())?;
        let (full, attempts) = self.shoot(&html, width, y.max(600), &work)?;
        let mut out: Vec<Rgba> = tops.iter().map(|(top, w, h)| full.crop_at(0, *top, *w, *h)).collect();
        if canary.is_some() {
            inject.check(&out.pop().ok_or("確かめの絵がない")?)?;
        }
        Ok((out, attempts))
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

    #[test]
    fn puts_the_instruction_before_the_root() {
        let inj = Inject { antialiased: true, ..Inject::default() };
        let out = String::from_utf8(inj.apply(b"<?xml version=\"1.0\"?><svg/>").unwrap()).unwrap();
        assert!(
            out.starts_with("<?xml version=\"1.0\"?><?xml-stylesheet type=\"text/css\" href=\"data:text/css;base64,")
        );
        assert!(out.ends_with("\"?><svg/>"));
        assert_eq!(Inject::default().apply(b"<svg/>").unwrap(), b"<svg/>");
        assert_ne!(inj.mark(), Inject::default().mark());
    }

    #[test]
    fn renames_only_bare_generics_in_font_family() {
        let inj = Inject {
            generics: vec![("serif".into(), "Noto Serif".into()), ("sans-serif".into(), "Noto Sans".into())],
            ..Inject::default()
        };
        let r = |s: &str| String::from_utf8(inj.rename(s.as_bytes())).unwrap();
        assert_eq!(r("<t font-family=\"serif\">serif</t>"), "<t font-family=\"'Noto Serif'\">serif</t>");
        assert_eq!(r("<t font-family='A, sans-serif'/>"), "<t font-family='A,\"Noto Sans\"'/>");
        assert_eq!(
            r("<style>t{font-family: 'serif', SERIF}</style>"),
            "<style>t{font-family: 'serif','Noto Serif'}</style>"
        );
        assert_eq!(r("<t style=\"font-family:serif;x:serif\"/>"), "<t style=\"font-family:'Noto Serif';x:serif\"/>");
        assert_eq!(r("font-family font-family"), "font-family font-family");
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
        let shot = |f: &str, inj: &Inject| Shot {
            svg: inj.apply(svg(f).as_bytes()).unwrap(),
            px: (400, 50),
            css: (400.0, 50.0),
        };
        let shots = [shot("Injected", &inj), shot("STIX Two Text", &inj), shot("Times", &inj)];
        let (img, _) = chrome.render_injected(&shots, &inj, &dir).unwrap();
        assert!(img[0] == img[1] && img[0] != img[2]);
        let mut broken = inj.clone();
        broken.faces[0].bytes[40..400].fill(0xff);
        broken.system.push("No Such Font".into());
        let e = chrome.render_injected(&[shot("Injected", &broken)], &broken, &dir).unwrap_err();
        assert!(
            e.contains("Injected（STIXTwoText") && e.contains("No Such Font") && !e.contains("STIX Two Text"),
            "{e}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
