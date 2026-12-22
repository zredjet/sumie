//! Chrome に渡す写しの、書体の指定の書き換え（m5-plan.md §5.1）：`font-family` の属性・`style` の属性・`<style>` の中の
//! `font-family` と `font`（一括の書き方）の家の並びを読み、並びの項目を呼び手の決めで替えて、末に代わりの書体を足す。
//!
//! 読むのは書体の指定だけで、ほかのバイトは変えない。読めない書き方（DTD の実体の中の指定・`var()` の中の総称・`caption` など）は
//! そのまま残す：本当に使われた書体は、撮ったあとに [`crate::gate_fonts`] が DOM で確かめる。

use std::borrow::Cow;
use std::ops::Range;

/// 家の並びの項目 1 つ。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    /// 引用符のない名前（続く空白を 1 つにまとめ、エスケープを解いたもの）。総称もここに入る
    Bare(String),
    /// 引用符のある名前
    Quoted(String),
    /// 名前でないもの（`var(--f)` など）
    Other(String),
}

/// 並びの項目の替え方：`None` は並びから外す、`Some` は CSS の字面。
pub type Map<'a> = &'a mut dyn FnMut(&Item) -> Option<String>;

/// CSS の文字列（引用符つき）。
pub fn css_string(s: &str) -> String {
    let mut o = String::from("'");
    for c in s.chars() {
        if matches!(c, '\'' | '\\' | '<' | '&') || (c as u32) < 0x20 {
            o.push_str(&format!("\\{:x} ", c as u32));
        } else {
            o.push(c);
        }
    }
    o.push('\'');
    o
}

fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0c)
}

/// `i` にある文字列（引用符から）・コメント・エスケープの終わり。どれでもなければ `None`。
fn skip(b: &[u8], i: usize) -> Option<usize> {
    match b[i] {
        q @ (b'"' | b'\'') => {
            let mut j = i + 1;
            while j < b.len() && b[j] != q {
                j += if b[j] == b'\\' { 2 } else { 1 };
            }
            Some((j + 1).min(b.len()))
        }
        b'/' if b.get(i + 1) == Some(&b'*') => {
            Some(b[i + 2..].windows(2).position(|w| w == b"*/").map_or(b.len(), |n| i + n + 4))
        }
        b'\\' => Some((i + 2).min(b.len())),
        _ => None,
    }
}

/// いちばん外（文字列・コメント・かっこの外）の `sep` で分ける。
fn split_top(s: &str, sep: impl Fn(u8) -> bool) -> Vec<Range<usize>> {
    let (b, mut out, mut from, mut depth, mut i) = (s.as_bytes(), Vec::new(), 0, 0i32, 0);
    while i < b.len() {
        if let Some(j) = skip(b, i) {
            i = j;
            continue;
        }
        match b[i] {
            b'(' => depth += 1,
            b')' => depth -= 1,
            c if depth <= 0 && sep(c) => {
                out.push(from..i);
                from = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    out.push(from..b.len());
    out
}

/// 文字列の外のコメントを空白に替える。
fn without_comments(s: &str) -> String {
    let (b, mut out, mut from, mut i) = (s.as_bytes(), String::new(), 0, 0);
    while i < b.len() {
        match skip(b, i) {
            Some(j) => {
                if b[i] == b'/' {
                    out.push_str(&s[from..i]);
                    out.push(' ');
                    from = j;
                }
                i = j;
            }
            None => i += 1,
        }
    }
    out.push_str(s.get(from..).unwrap_or(""));
    out
}

/// CSS のエスケープを解く。
fn unescape(s: &str) -> String {
    let (mut out, mut it) = (String::new(), s.chars().peekable());
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let mut hex = String::new();
        while hex.len() < 6 && it.peek().is_some_and(char::is_ascii_hexdigit) {
            hex.extend(it.next());
        }
        if hex.is_empty() {
            out.extend(it.next());
        } else {
            out.push(u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32).unwrap_or('\u{fffd}'));
            if it.peek().is_some_and(|c| c.is_ascii() && is_space(*c as u8)) {
                it.next();
            }
        }
    }
    out
}

/// 引用符のない名前の 1 語が CSS の識別子か。
fn is_ident(w: &str) -> bool {
    let rest = w.strip_prefix("--").or_else(|| w.strip_prefix('-')).unwrap_or(w);
    let first = rest.chars().next();
    let start = first.is_some_and(|c| c.is_ascii_alphabetic() || c == '_' || c == '\\' || !c.is_ascii());
    (start || w.starts_with("--"))
        && rest.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '\\') || !c.is_ascii())
}

/// 項目を読む。CSS として正しくなければ `None`（その宣言は丸ごと無効）。
fn item(s: &str) -> Option<Item> {
    let s = s.trim_matches(|c: char| c.is_ascii() && is_space(c as u8));
    let b = s.as_bytes();
    if b.is_empty() {
        return None;
    }
    if b[0] == b'"' || b[0] == b'\'' {
        let closed = b.len() >= 2 && skip(b, 0) == Some(b.len()) && b[b.len() - 1] == b[0];
        return closed.then(|| Item::Quoted(unescape(&s[1..s.len() - 1])));
    }
    if s.contains('(') {
        return Some(Item::Other(s.into()));
    }
    let words: Vec<&str> = s.split(|c: char| c.is_ascii() && is_space(c as u8)).filter(|w| !w.is_empty()).collect();
    words.iter().all(|w| is_ident(w)).then(|| Item::Bare(unescape(&words.join(" "))))
}

/// 家の並びを替える。無効な並びと、`inherit` などの全体の語は `None`（替えない）。
fn family_list(list: &str, map: Map<'_>, tail: &[String]) -> Option<String> {
    let list = without_comments(list);
    let items: Option<Vec<Item>> = split_top(&list, |c| c == b',').into_iter().map(|r| item(&list[r])).collect();
    let items = items?;
    if let [Item::Bare(w)] = &items[..]
        && ["inherit", "initial", "unset", "revert", "revert-layer"].iter().any(|k| w.eq_ignore_ascii_case(k))
    {
        return None;
    }
    let mut out: Vec<String> = items.iter().filter_map(map).collect();
    out.extend(tail.iter().map(|t| css_string(t)));
    (!out.is_empty()).then(|| out.join(","))
}

/// `font` の値の、家の並びの始まり（大きさと行の高さのあと）。`caption` などは `None`。
fn family_at(value: &str) -> Option<usize> {
    const SIZES: [&str; 11] = [
        "xx-small",
        "x-small",
        "small",
        "medium",
        "large",
        "x-large",
        "xx-large",
        "xxx-large",
        "smaller",
        "larger",
        "math",
    ];
    let words: Vec<Range<usize>> = split_top(value, is_space).into_iter().filter(|r| !r.is_empty()).collect();
    let size = |w: &str| {
        let w = w.split('/').next().unwrap_or("").to_ascii_lowercase();
        let number = w.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '.' | '+'));
        // `oblique 10deg` の角度は大きさでない
        let angle = ["deg", "grad", "rad", "turn"].iter().any(|u| w.ends_with(u));
        let unit = !angle && w.ends_with(|c: char| c.is_ascii_alphabetic() || c == '%');
        SIZES.contains(&w.as_str()) || (number && (unit || w == "0")) || w.contains('(')
    };
    let mut k = words.iter().position(|r| size(&value[r.clone()]))?;
    // 行の高さ：`12px/1.2`・`12px /1.2`・`12px/ 1.2`・`12px / 1.2`
    if value[words[k].clone()].ends_with('/') {
        k += 1;
    } else if let Some(next) = words.get(k + 1).filter(|r| value[r.start..].starts_with('/')) {
        k += if next.len() == 1 { 2 } else { 1 };
    }
    words.get(k + 1).map(|r| r.start)
}

/// 宣言の値を替える（`prop` は小文字の `font-family` か `font`）。
fn value(prop: &str, value: &str, map: Map<'_>, tail: &[String]) -> Option<String> {
    let value = without_comments(value);
    let parts = split_top(&value, |c| c == b'!');
    let (body, important) = (&value[parts[0].clone()], &value[parts[0].end..]);
    let at = if prop == "font" { family_at(body)? } else { 0 };
    Some(format!("{}{}{important}", &body[..at], family_list(&body[at..], map, tail)?))
}

/// CSS の書体の宣言を替える（`inline` は `style` の属性の中身）。`@font-face` などの記述子は替えない。替えなければ `None`。
fn css(s: &str, inline: bool, map: Map<'_>, tail: &[String]) -> Option<String> {
    let b = s.as_bytes();
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    let mut declaration = |r: Range<usize>| {
        // 頭の空白とコメントを飛ばして、プロパティの名前を読む
        let mut i = r.start;
        while i < r.end && (is_space(b[i]) || b[i..].starts_with(b"/*")) {
            i = skip(b, i).unwrap_or(i + 1);
        }
        let Some(colon) = b[i.min(r.end)..r.end].iter().position(|c| *c == b':').map(|n| i + n) else { return };
        let name = without_comments(&s[i..colon]).trim_ascii().to_ascii_lowercase();
        if (name == "font-family" || name == "font")
            && let Some(v) = value(&name, &s[colon + 1..r.end], map, tail)
        {
            edits.push((colon + 1..r.end, v));
        }
    };
    // 開いているかたまりごとに、記述子のかたまりか
    let (mut open, mut from, mut depth, mut i): (Vec<bool>, usize, i32, usize) = (Vec::new(), 0, 0, 0);
    while i < b.len() {
        if let Some(j) = skip(b, i) {
            i = j;
            continue;
        }
        let read = open.last().map_or(inline, |descriptors| !descriptors);
        match b[i] {
            b'(' => depth += 1,
            b')' => depth -= 1,
            _ if depth > 0 => {}
            b'{' => {
                let prelude = without_comments(&s[from..i]).trim_ascii().to_ascii_lowercase();
                open.push(
                    ["@font-face", "@font-feature-values", "@font-palette-values", "@counter-style"]
                        .iter()
                        .any(|k| prelude.starts_with(k)),
                );
                from = i + 1;
            }
            c @ (b';' | b'}') => {
                if read {
                    declaration(from..i);
                }
                if c == b'}' {
                    open.pop();
                }
                from = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    if open.last().map_or(inline, |d| !d) {
        declaration(from.min(b.len())..b.len());
    }
    if edits.is_empty() {
        return None;
    }
    let (mut out, mut at) = (String::new(), 0);
    for (r, v) in edits {
        out.push_str(&s[at..r.start]);
        out.push_str(&v);
        at = r.end;
    }
    out.push_str(&s[at..]);
    Some(out)
}

/// XML の参照を解く。DTD の実体があれば `None`（字面からはわからない）。
pub fn decode(s: &str) -> Option<Cow<'_, str>> {
    if !s.contains('&') {
        return Some(Cow::Borrowed(s));
    }
    let (mut out, mut rest) = (String::new(), s);
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let end = rest[i..].find(';')? + i;
        out.push(match &rest[i + 1..end] {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            r => {
                let n = r.strip_prefix('#')?;
                let n = match n.strip_prefix('x') {
                    Some(h) => u32::from_str_radix(h, 16),
                    None => n.parse(),
                };
                char::from_u32(n.ok()?)?
            }
        });
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    Some(Cow::Owned(out))
}

fn encode(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}

/// 文書の書体の指定を替えた写し。属性の値で選ぶ規則（`[font-family=…]`・`[style…]`）があれば、替えると選び方が変わるので誤り。
pub fn rewrite(svg: &str, map: Map<'_>, tail: &[String]) -> Result<String, String> {
    let (b, mut out, mut done, mut i) = (svg.as_bytes(), String::new(), 0, 0);
    let find = |from: usize, pat: &str| svg.get(from..).and_then(|s| s.find(pat)).map(|n| from + n + pat.len());
    // `<style>` の中身の始まり
    let mut style: Option<usize> = None;
    let mut root = true;
    let mut put = |r: Range<usize>, new: &str| {
        out.push_str(&svg[done..r.start]);
        out.push_str(new);
        done = r.end;
    };
    while let Some(at) = svg.get(i..).and_then(|s| s.find('<')).map(|n| i + n) {
        let rest = &svg[at..];
        if rest.starts_with("<!--") {
            i = find(at + 4, "-->").ok_or("コメントが閉じない")?;
        } else if rest.starts_with("<![CDATA[") {
            i = find(at, "]]>").ok_or("CDATA が閉じない")?;
        } else if rest.starts_with("<?") {
            i = find(at, "?>").ok_or("処理命令が閉じない")?;
        } else if rest.starts_with("<!") {
            i = crate::inject::doctype_end(b, at)?;
        } else if rest.starts_with("</") {
            if let Some(from) = style.take()
                && let Some(text) = style_text(&svg[from..at])
            {
                let flat: String = without_comments(&text).split_ascii_whitespace().collect();
                if flat.contains("[font-family") || flat.contains("[style") {
                    return Err("書体の属性の値で選ぶ規則がある（写しで値を替えられない）".into());
                }
                if let Some(new) = css(&text, false, map, tail) {
                    put(from..at, &encode(&new));
                }
            }
            i = find(at, ">").ok_or("タグが閉じない")?;
        } else {
            let mut j = at + 1;
            while j < b.len() && !is_space(b[j]) && !matches!(b[j], b'>' | b'/') {
                j += 1;
            }
            let name = svg[at + 1..j].rsplit(':').next().unwrap_or("");
            // SVG のフォントの記述子は、書体の指定でない
            let descriptor = matches!(name, "font-face" | "font-face-name" | "font" | "glyph" | "missing-glyph");
            loop {
                while j < b.len() && (is_space(b[j]) || b[j] == b'/') {
                    j += 1;
                }
                if *b.get(j).ok_or("タグが閉じない")? == b'>' {
                    break;
                }
                let key = j;
                while j < b.len() && !is_space(b[j]) && !matches!(b[j], b'=' | b'>') {
                    j += 1;
                }
                let (start, key) = (key, &svg[key..j]);
                while j < b.len() && (is_space(b[j]) || b[j] == b'=') {
                    j += 1;
                }
                let quote = match b.get(j) {
                    Some(q @ (b'"' | b'\'')) => *q as char,
                    _ => return Err("属性の値に引用符がない".into()),
                };
                let from = j + 1;
                j = find(from, &quote.to_string()).ok_or("属性の引用符が閉じない")?;
                let value = from..j - 1;
                if descriptor || !(key == "font-family" || key == "style") {
                    continue;
                }
                let Some(text) = decode(&svg[value.clone()]) else { continue };
                let new = if key == "style" { css(&text, true, map, tail) } else { family_list(&text, map, tail) };
                if let Some(new) = new {
                    put(value, &encode(&new));
                } else if root && key == "font-family" {
                    // 根の要素の、無効な並びと `inherit` などは、指定がないのと同じ。属性があると、代わりの書体が当たらない
                    put(start..j, "");
                }
            }
            root = false;
            i = j + 1;
            if name == "style" && b[j - 1] != b'/' {
                style = Some(i);
            }
        }
    }
    out.push_str(&svg[done..]);
    Ok(out)
}

/// `<style>` の中身の CSS（コメントを除き、CDATA を開き、参照を解いたもの）。DTD の実体があれば `None`。
fn style_text(s: &str) -> Option<String> {
    let (mut out, mut rest) = (String::new(), s);
    loop {
        let next = rest.find("<!").unwrap_or(rest.len());
        out.push_str(&decode(&rest[..next])?);
        rest = &rest[next..];
        if rest.is_empty() {
            return Some(out);
        }
        let (head, tail) = if rest.starts_with("<![CDATA[") { (9, "]]>") } else { (4, "-->") };
        let end = rest.get(head..)?.find(tail)? + head;
        if head == 9 {
            out.push_str(&rest[head..end]);
        }
        rest = &rest[end + 3..];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `serif` を `S` に、`Gone` を外し、末に `D` を足す。
    fn r(s: &str) -> String {
        let mut map = |i: &Item| match i {
            Item::Bare(n) if n.eq_ignore_ascii_case("serif") => Some("'S'".to_string()),
            Item::Bare(n) | Item::Quoted(n) if n == "Gone" => None,
            Item::Bare(n) | Item::Quoted(n) => Some(css_string(n)),
            Item::Other(o) => Some(o.clone()),
        };
        rewrite(s, &mut map, &["D".to_string()]).unwrap().replace("&apos;", "'")
    }

    #[test]
    fn rewrites_the_attribute() {
        assert_eq!(r("<t font-family=\"serif\">serif</t>"), "<t font-family=\"'S','D'\">serif</t>");
        assert_eq!(r("<t font-family = 'A  B, Gone,&quot;Gone&quot;, SERIF'/>"), "<t font-family = ''A B','S','D''/>");
        assert_eq!(r("<t font-family=\"Test&#32;\u{a0}X\"/>"), "<t font-family=\"'Test \u{a0}X','D'\"/>");
        assert_eq!(r("<t font-family=\"Gone\"/>"), "<t font-family=\"'D'\"/>");
        // 無効な並び・全体の語・DTD の実体・記述子はそのまま（根の要素では、無効な並びと全体の語の属性を外す）
        for s in ["", "A,", ",A", "12px", "Source Sans 3", "'A", "inherit", "INITIAL", "&f;"] {
            let t = format!("<g><t font-family=\"{s}\"/></g>");
            assert_eq!(r(&t), t);
            if s != "&f;" {
                assert_eq!(r(&format!("<t a=\"\" font-family=\"{s}\" b=\"\"/>")), "<t a=\"\"  b=\"\"/>");
            }
        }
        assert_eq!(r("<t font-family=\"&f;\"/>"), "<t font-family=\"&f;\"/>");
        for s in
            ["<font-face font-family=\"serif\"/>", "<t x:font-family=\"serif\"/>", "<t a=\"font-family='serif'\"/>"]
        {
            assert_eq!(r(s), s);
        }
    }

    #[test]
    fn rewrites_declarations() {
        let d = |s: &str| {
            let out = r(&format!("<t style=\"{s}\"/>"));
            out["<t style=\"".len()..out.len() - 3].to_string()
        };
        assert_eq!(d("font-family:serif;x:serif"), "font-family:'S','D';x:serif");
        assert_eq!(d("fill:red; FONT-FAMILY : serif !important"), "fill:red; FONT-FAMILY :'S','D'!important");
        assert_eq!(d("/*;*/font-family:/*x*/serif/**/"), "/*;*/font-family:'S','D'");
        assert_eq!(d("font-family:var(--f, serif)"), "font-family:var(--f, serif),'D'");
        assert_eq!(
            d("fill:url(a;font-family:serif);font-family:A\\42 c"),
            "fill:url(a;font-family:serif);font-family:'ABc','D'"
        );
        for s in
            ["font-family:", "font-family:inherit", "--font-family:serif", "font-size:9px", "x:'font-family:serif;"]
        {
            assert_eq!(d(s), s);
        }
        // 一括の書き方
        assert_eq!(d("font:36px serif"), "font:36px 'S','D'");
        assert_eq!(d("font: italic 700 12px/1.2 Gone, serif"), "font: italic 700 12px/1.2 'S','D'");
        assert_eq!(d("font:bold 12px / 1.2 A"), "font:bold 12px / 1.2 'A','D'");
        assert_eq!(d("font:12px/ 2 A"), "font:12px/ 2 'A','D'");
        assert_eq!(d("font:small-caps x-large A"), "font:small-caps x-large 'A','D'");
        assert_eq!(d("font:calc(1px + 2px) A"), "font:calc(1px + 2px) 'A','D'");
        assert_eq!(d("font:oblique 10deg 40px A"), "font:oblique 10deg 40px 'A','D'");
        assert_eq!(d("font:oblique -.1turn 40px A"), "font:oblique -.1turn 40px 'A','D'");
        for s in ["font:caption", "font:inherit", "font:12px", "font:700 serif"] {
            assert_eq!(d(s), s);
        }
    }

    #[test]
    fn rewrites_the_style_element() {
        let s = |s: &str| r(&format!("<svg><style type=\"text/css\">{s}</style><t/></svg>"));
        let w = |s: &str| format!("<svg><style type=\"text/css\">{s}</style><t/></svg>");
        assert_eq!(s("a:hover{font-family:serif}b{x:y}"), w("a:hover{font-family:'S','D'}b{x:y}"));
        assert_eq!(s("<![CDATA[a>b{font:9px serif;}]]>"), w("a&gt;b{font:9px 'S','D';}"));
        assert_eq!(s("<!-- a{font-family:serif} -->a{}"), w("<!-- a{font-family:serif} -->a{}"));
        assert_eq!(
            s("@font-face{font-family:serif;src:x}@media all{a{font-family:serif}}"),
            w("@font-face{font-family:serif;src:x}@media all{a{font-family:'S','D'}}")
        );
        // かたまりの外・閉じないかたまり・DTD の実体
        assert_eq!(s("font-family:serif;"), w("font-family:serif;"));
        assert_eq!(s("a{font-family:serif"), w("a{font-family:'S','D'"));
        assert_eq!(s("&x;a{font-family:serif}"), w("&x;a{font-family:serif}"));
        let mut keep = |_: &Item| None;
        assert!(rewrite("<svg><style>a[ font-family='x']{}</style></svg>", &mut keep, &[]).is_err());
    }

    #[test]
    fn leaves_the_rest_of_the_document() {
        for s in [
            "<?xml version='1.0'?><!DOCTYPE svg [<!ENTITY f \"<t font-family='serif'/>\">]><svg/>",
            "<svg><!-- <t font-family=\"serif\"/> --><![CDATA[<t font-family=\"serif\"/>]]></svg>",
            "<svg><style/><t>a{font-family:serif}</t></svg>",
            "",
        ] {
            assert_eq!(r(s), s);
        }
        let mut keep = |_: &Item| None;
        for bad in ["<t", "<t a=b>", "<t a=\"", "<!-- ", "<?x"] {
            assert!(rewrite(bad, &mut keep, &[]).is_err(), "{bad}");
        }
    }
}
