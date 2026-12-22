//! 書体の選び方の照らし（`sumie-tools font-pick`。M5 の単位 F）。問いの表（書体の名前・太さ・幅・傾き・言語・文字）を読み、sumie と resvg が
//! 選んだ書体を、問い 1 つに 1 行の表で書き出す。`--svg` では、同じ問いを Chrome に見せる SVG も書く（Chrome が使った書体は、`dom` の
//! 命令で読む）。
//!
//! 表の 1 行はタブで分けた 6 列：`font-family` の名前（`|` で分ける。`"` で始まる名前は引用符つき）・太さ・幅（%）・傾き
//! （`normal`・`italic`・`oblique 14`）・言語の札・文字。`#` で始まる行は読み飛ばす。
//!
//! `--add` は、集まりの終わりに足すフォントのファイル（macOS があとから取り込んだ書体など。resvg には渡さない）。
//!
//! システムの書体から作った結果は手元（`local/`）だけに置き、リポジトリに入れない。

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use resvg::usvg;
use sumie::fuzzing::{FontPick, FontQuery, FontSlope, font_names, font_picks};
use sumie::{FontKey, FontLimits, FontSet, FontSource, GenericFamilies, StyleDefaults};

use crate::corpus::{arg, check_args, num_arg, workspace_root};
use crate::oracle::{Fonts, KURA_GENERIC, Resvg, SYSTEM_FONT_DIRS, font_files};

/// macOS の画面の文字の書体の家（`system-ui`）。
const SYSTEM_UI: &str = "System Font";

/// 問い 1 つ（表の 1 行）。
struct Row<'a> {
    families: Vec<(&'a str, bool)>,
    weight: f64,
    stretch: f64,
    slope: FontSlope,
    slope_text: &'a str,
    language: &'a str,
    text: &'a str,
    chars: Vec<char>,
}

fn row(line: &str) -> Result<Row<'_>, String> {
    let bad = |what: &str| format!("{what}：{line}");
    let c: Vec<&str> = line.split('\t').collect();
    let [families, weight, stretch, slope, language, text] = c[..] else { return Err(bad("6 列でない")) };
    let number = |s: &str| s.parse::<f64>().map_err(|_| bad("数でない"));
    let name = |n| match str::strip_prefix(n, '"') {
        Some(q) => (q, true),
        None => (n, false),
    };
    Ok(Row {
        families: families.split('|').filter(|n| !n.is_empty()).map(name).collect(),
        weight: number(weight)?,
        stretch: number(stretch)?,
        slope: match slope {
            "normal" => FontSlope::Normal,
            "italic" => FontSlope::Italic,
            s => FontSlope::Oblique(number(s.strip_prefix("oblique ").ok_or_else(|| bad("傾き"))?)?),
        },
        slope_text: slope,
        language,
        text,
        chars: text.chars().collect(),
    })
}

/// XML の属性の値と文字の中身。
fn escaped(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '&' | '<' | '"' => _ = write!(out, "&#{};", u32::from(c)),
            c => out.push(c),
        }
    }
    out
}

/// 問いの並びの SVG（`text` の id は、表の中の番号）。
fn svg(rows: &[Row<'_>], from: usize) -> String {
    let height = 40 * rows.len() + 40;
    let mut out = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"600\" height=\"{height}\">\n");
    for (k, r) in rows.iter().enumerate() {
        let mut families = String::new();
        for (name, quoted) in &r.families {
            let sep = if families.is_empty() { "" } else { ", " };
            let quoted_name = || format!("'{}'", name.replace('\\', "\\\\").replace('\'', "\\'"));
            _ = write!(families, "{sep}{}", if *quoted { quoted_name() } else { (*name).to_string() });
        }
        let style = format!(
            "font-family: {families}; font-weight: {}; font-stretch: {}%; font-style: {}{}",
            r.weight,
            r.stretch,
            r.slope_text,
            if r.slope_text.starts_with("oblique") { "deg" } else { "" }
        );
        let lang = if r.language.is_empty() { String::new() } else { format!(" xml:lang=\"{}\"", escaped(r.language)) };
        let (y, id) = (40 * (k + 1), from + k);
        let (style, text) = (escaped(&style), escaped(r.text));
        _ = writeln!(
            out,
            "<text id=\"t{id}\" x=\"10\" y=\"{y}\" font-size=\"24\"{lang} style=\"{style}\">{text}</text>"
        );
    }
    out.push_str("</svg>\n");
    out
}

/// resvg が使った書体（`text` の id → PostScript の名前。使った順で、重ならない）。
fn resvg_fonts(resvg: &Resvg, svg: &str) -> Result<HashMap<String, Vec<String>>, String> {
    let tree = resvg.tree(svg.as_bytes())?;
    let mut out = HashMap::new();
    let mut stack = vec![tree.root()];
    while let Some(g) = stack.pop() {
        for n in g.children() {
            match n {
                usvg::Node::Group(g) => stack.push(g),
                usvg::Node::Text(t) => {
                    let mut names: Vec<String> = Vec::new();
                    for gl in t.layouted().iter().flat_map(|s| &s.positioned_glyphs) {
                        let name = tree.fontdb().face(gl.font).map(|f| f.post_script_name.clone()).unwrap_or_default();
                        if !names.contains(&name) {
                            names.push(name);
                        }
                    }
                    out.insert(t.id().to_string(), names);
                }
                _ => {}
            }
        }
    }
    Ok(out)
}

/// 書体 1 つの答え：PostScript の名前（小文字）に、足りないもの（`-mark`・`-base`）・太字の書体（`+b`）・斜体の書体（`+i`）・軸で届いた太さ
/// （`@550`）の印を付けたもの。
fn describe(p: &FontPick, names: &[String]) -> String {
    let mut out = names[p.face as usize].clone();
    for (on, mark) in [(p.missing == 1, "-mark"), (p.missing == 2, "-base"), (p.bold, "+b"), (p.sloped, "+i")] {
        if on {
            out.push_str(mark);
        }
    }
    if p.reached {
        _ = write!(out, "@{}", f64::from(p.weight) / 65536.0);
    }
    out
}

pub fn run(args: &[String]) -> Result<(), String> {
    check_args(args, &["--fonts", "--add", "--out", "--svg", "--per"], &[], 1)?;
    let table = PathBuf::from(args.first().ok_or("問いの表")?);
    let read = std::fs::read_to_string(&table).map_err(|e| format!("{}：{e}", table.display()))?;
    let rows = read.lines().filter(|l| !l.is_empty() && !l.starts_with('#')).map(row).collect::<Result<Vec<_>, _>>()?;
    let fonts = Fonts::parse(arg(args, "--fonts").unwrap_or("system"))?;
    let out = arg(args, "--out").map(PathBuf::from).unwrap_or_else(|| workspace_root().join("local/fonts/picks.tsv"));
    let per = num_arg::<usize>(args, "--per", 200)?.max(1);

    let dirs: Vec<PathBuf> = match &fonts {
        Fonts::System => SYSTEM_FONT_DIRS.iter().map(PathBuf::from).collect(),
        Fonts::Dir(d) => vec![d.clone()],
        Fonts::None => vec![],
    };
    let load = |p: &Path| -> Result<FontSource, String> {
        let data = std::fs::read(p).map_err(|e| format!("{}：{e}", p.display()))?;
        Ok(FontSource { key: FontKey([0; 32]), data: Arc::new(data) })
    };
    let added = arg(args, "--add").unwrap_or("").split(',').filter(|p| !p.is_empty()).map(PathBuf::from);
    let sources = font_files(&dirs).into_iter().chain(added).map(|p| load(&p)).collect::<Result<Vec<_>, _>>()?;
    let set = FontSet::new(&sources, &FontLimits::DEFAULT, &sumie::Never).map_err(|e| format!("{e:?}"))?;
    if set.faces().is_empty() {
        return Err("読める書体が 1 つもない".into());
    }
    let mut names = vec![String::from("?"); set.faces().len()];
    font_names(&set, &mut |kind, name, face| {
        if kind == 2 {
            names[face as usize] = String::from_utf8_lossy(name).into_owned();
        }
    });

    let generic: Vec<[&str; 1]> = KURA_GENERIC.iter().map(|g| [g.1]).collect();
    let style = StyleDefaults {
        generic: GenericFamilies {
            serif: &generic[0],
            sans_serif: &generic[1],
            cursive: &generic[2],
            fantasy: &generic[3],
            monospace: &generic[4],
            system_ui: &[SYSTEM_UI],
            math: &["STIX Two Math"],
        },
        ..StyleDefaults::USVG
    };
    let queries: Vec<FontQuery<'_>> = rows
        .iter()
        .map(|r| FontQuery {
            families: &r.families,
            weight: r.weight,
            stretch: r.stretch,
            slope: r.slope,
            language: r.language,
            text: &r.chars,
        })
        .collect();
    let mut picks = vec![Vec::new(); rows.len()];
    let start = std::time::Instant::now();
    let (work, peak) =
        font_picks(&set, &style, &queries, &mut |k, p| picks[k].push(p)).map_err(|e| format!("{e:?}"))?;
    let time = start.elapsed().as_secs_f64();
    println!(
        "書体 {}・問い {}：{:.2} ms、手間 {work}（{:.2} ns／単位）、数えた山 {peak} バイト",
        set.faces().len(),
        rows.len(),
        time * 1e3,
        time * 1e9 / work.max(1) as f64
    );

    let resvg = Resvg::new(&fonts);
    let svg_dir = arg(args, "--svg").map(PathBuf::from);
    if let Some(d) = &svg_dir {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let mut lines = String::from("#番号\tsumie\tresvg\n");
    for (n, part) in rows.chunks(per).enumerate() {
        let doc = svg(part, n * per);
        if let Some(d) = &svg_dir {
            std::fs::write(d.join(format!("{n:03}.svg")), &doc).map_err(|e| e.to_string())?;
        }
        let used = resvg_fonts(&resvg, &doc)?;
        for (k, found) in picks.iter().enumerate().skip(n * per).take(part.len()) {
            let ours: Vec<String> = found.iter().map(|p| describe(p, &names)).collect();
            let theirs = used.get(&format!("t{k}")).map(|v| v.join(" ")).unwrap_or_default();
            _ = writeln!(lines, "{k}\t{}\t{theirs}", ours.join(" "));
        }
    }
    if let Some(d) = out.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    std::fs::write(&out, lines).map_err(|e| format!("{}：{e}", out.display()))?;
    println!("{}", out.display());
    Ok(())
}
