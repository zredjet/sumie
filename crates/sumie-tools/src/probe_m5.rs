//! `probe --set m5`：M5（文字）の描き方を決める照らし（m5-plan.md §7 の B 群）。
//!
//! 行（[`Case`]）ごとに、resvg（今の Kura。システムの書体）と Chrome（システムの書体。太らせは切る：A8）で描き、Chrome の DOM の
//! 測り（字ごとの位置・使った書体。[`crate::chrome_dom`]）と、resvg が置いた字形を並べる。推奨の描き方が両者と違う行は、推奨の
//! とおりに書き直した SVG を Chrome に描かせて「推奨」の列にする（この表を作ったときの sumie は、まだ文字を描けなかった）。
//!
//! 出力：試しの SVG と表は `--out`（`tests/svg/m5-probe/`）、絵と、問いごとに並べた 1 枚（`<問い>.png`）は `local/decide/m5/`。
//! `--dir <フォルダ>` は、試しの組の代わりに、そのフォルダの SVG を同じように描いて測る（調べもの用。書く所もそのフォルダ）。
//!
//! 使うのはシステムの書体なので、結果は macOS と Chrome の版に結びつく。
//!
//! `--set m6`（[`crate::probe_m6_cases`]）も同じ道で描く。こちらは `tests/fonts/` の書体だけを使い、Chrome には注ぎ込んで渡す
//! （[`Set::faces`]）。書いた SVG は書体を名前で指すだけで、書体そのものは持たない。

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use crate::chrome_dom::{DomDoc, doc_json, in_turn, measure};
use crate::image::{Rgba, write_png};
use crate::inject::{Inject, Shot, faces_from};
use crate::json::quote;
use crate::oracle::{Chrome, FontFile, Fonts, PlacedGlyph, Resvg, file_url, placed_glyphs};

/// 「推奨」の列に置く絵。
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Rec {
    /// Chrome の絵と同じ
    Chrome,
    /// resvg の絵と同じ
    Resvg,
    /// 推奨のとおりに書き直した中身を Chrome に描かせる
    Body(String),
}

/// 1 行。
#[derive(Debug, Clone)]
pub(crate) struct Case {
    /// 問いの番号（`B5` など）
    pub(crate) q: &'static str,
    pub(crate) name: String,
    /// 絵の行の見出し
    pub(crate) label: String,
    /// `<svg>` の中身
    pub(crate) body: String,
    /// 根の要素に足す属性（`xml:lang="ja"` など）
    pub(crate) root: &'static str,
    pub(crate) rec: Rec,
    pub(crate) size: (u32, u32),
}

/// 試しの組（`m5`・`m6`）。
pub(crate) struct Set {
    pub(crate) id: &'static str,
    /// 表の頭（題と説明）。`{version}` は Chrome の版
    pub(crate) head: &'static str,
    /// 問いの番号・題・説明
    pub(crate) questions: &'static [(&'static str, &'static str, &'static str)],
    pub(crate) cases: fn() -> Vec<Case>,
    /// 使う書体（`tests/fonts/resvg/` のファイルの名前）。空ならシステムの書体
    pub(crate) faces: &'static [&'static str],
}

pub(crate) const M5: Set = Set {
    id: "m5",
    head: "# M5 の照らし（試しの SVG）\n\n`cargo run -p sumie-tools --release -- probe --set m5` が作って描いた結果（m5-plan.md §7 の B 群）。\
           resvg は Kura の設定の 0.48.1、Chrome は\nヘッドレス（{version}）。どちらも macOS のシステムの書体で描く（書体はこのリポジトリに入れない。結果は OS と\n\
           Chrome の版に結びつく）。試しの SVG はこのリポジトリのために書いたもの（MIT OR Apache-2.0）。\n\n\
           「書体」は使った書体と字形の数（Chrome は名前の順、resvg は置いた順）、「位置」は字ごとの始めの位置（Chrome は DOM の字、resvg は\n\
           字形の原点）。「推奨」は、問いの推奨の描き方がどちらと同じか。\n",
    questions: crate::probe_m5_cases::QUESTIONS,
    cases: crate::probe_m5_cases::cases,
    faces: &[],
};

/// 1 つの SVG の結果。
struct Seen {
    resvg: Result<(Rgba, Vec<Vec<PlacedGlyph>>), String>,
    chrome: Rgba,
    rec: Option<Rgba>,
    dom: DomDoc,
}

pub(crate) fn document(body: &str, root: &str, (w, h): (u32, u32)) -> String {
    let sp = if root.is_empty() { "" } else { " " };
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" width=\"{w}\" height=\"{h}\"{sp}{root}>\n\
         <rect width=\"{w}\" height=\"{h}\" fill=\"#fff\"/>\n{body}\n</svg>\n"
    )
}

/// 使った書体（Chrome。`名前×字形の数`）。
fn dom_fonts(d: &DomDoc) -> String {
    let all: Vec<String> = d
        .texts
        .iter()
        .map(|t| t.fonts.iter().map(|f| format!("{}×{}", f.post_script, f.glyphs)).collect::<Vec<_>>().join(" "))
        .collect();
    all.join(" ／ ")
}

/// `getBBox` の箱（[左, 上, 幅, 高さ]）。
fn dom_boxes(d: &DomDoc) -> String {
    let one = |b: &[f64; 4]| b.iter().map(|v| format!("{v:.1}")).collect::<Vec<_>>().join(" ");
    d.texts.iter().map(|t| one(&t.bbox)).collect::<Vec<_>>().join(" ／ ")
}

/// 使った書体（resvg。置いた順に、続く同じ書体はまとめる）。
fn resvg_fonts(g: &[Vec<PlacedGlyph>]) -> String {
    let one = |t: &Vec<PlacedGlyph>| {
        let mut runs: Vec<(&str, usize)> = Vec::new();
        for p in t {
            match runs.last_mut() {
                Some((n, k)) if *n == p.post_script => *k += 1,
                _ => runs.push((&p.post_script, 1)),
            }
        }
        runs.iter().map(|(n, k)| format!("{n}×{k}")).collect::<Vec<_>>().join(" ")
    };
    g.iter().map(one).collect::<Vec<_>>().join(" ／ ")
}

/// 字ごとの始めの位置（Chrome。縦が動かなければ横だけ）。
fn dom_starts(d: &DomDoc) -> String {
    let all: Vec<String> =
        d.texts
            .iter()
            .map(|t| {
                let flat = t.chars.windows(2).all(|w| w[0].start[1] == w[1].start[1]);
                t.chars
                    .iter()
                    .map(|c| {
                        if flat { format!("{:.1}", c.start[0]) } else { format!("{:.1},{:.1}", c.start[0], c.start[1]) }
                    })
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect();
    all.join(" ／ ")
}

fn resvg_starts(g: &[Vec<PlacedGlyph>]) -> String {
    let one = |t: &Vec<PlacedGlyph>| {
        let flat = t.windows(2).all(|w| w[0].at.1 == w[1].at.1);
        t.iter()
            .map(|p| if flat { format!("{:.1}", p.at.0) } else { format!("{:.1},{:.1}", p.at.0, p.at.1) })
            .collect::<Vec<_>>()
            .join(" ")
    };
    g.iter().map(one).collect::<Vec<_>>().join(" ／ ")
}

/// `cases` を描いて測る。SVG は `<dir>/<名前>.svg` に書く。
fn draw(set: &Set, cases: &[Case], dir: &Path, work: &Path) -> Result<(Vec<Seen>, String), String> {
    let chrome = Chrome::find()?;
    // 絵と DOM の測りで、1 つに 2 回か 3 回
    chrome.guard.check(cases.iter().map(|c| 2 + usize::from(matches!(c.rec, Rec::Body(_)))).sum())?;
    let mut fonts: Vec<FontFile> = Vec::new();
    for name in set.faces {
        let file = crate::corpus::workspace_root().join("tests/fonts/resvg").join(name);
        let bytes = std::fs::read(&file).map_err(|e| format!("{}：{e}", file.display()))?;
        fonts.push((file, std::sync::Arc::new(bytes)));
    }
    let inject = Inject { faces: faces_from(&fonts)?, antialiased: true, ..Inject::default() };
    let web = !fonts.is_empty();
    // DOM の測りは、注ぎ込んだ写しを開く（注ぎ込む書体がなければ、書いた SVG そのもの）
    let copies = work.join("copies");
    std::fs::create_dir_all(&copies).map_err(|e| e.to_string())?;
    let mut files = Vec::new();
    let mut shots = Vec::new();
    for c in cases {
        let svg = document(&c.body, c.root, c.size);
        let file = dir.join(format!("{}.svg", c.name));
        std::fs::write(&file, &svg).map_err(|e| format!("{}：{e}", file.display()))?;
        if web {
            let copy = copies.join(format!("{}.svg", c.name));
            std::fs::write(&copy, inject.insert(svg.as_bytes())?).map_err(|e| format!("{}：{e}", copy.display()))?;
            files.push(copy);
        } else {
            files.push(file);
        }
        let css = (c.size.0 as f32, c.size.1 as f32);
        shots.push(Shot { svg: inject.insert(svg.as_bytes())?, px: c.size, css });
        if let Rec::Body(b) = &c.rec {
            shots.push(Shot { svg: inject.insert(document(b, c.root, c.size).as_bytes())?, px: c.size, css });
        }
    }
    // resvg（書体の読み込みは 1 度だけ）と Chrome（絵のあとに DOM の測り。1 枚ずつ別の Chrome）を同時に走らせる
    std::thread::scope(|s| {
        let resvg = std::thread::Builder::new()
            .stack_size(256 << 20)
            .spawn_scoped(s, || {
                let resvg = if web {
                    let generic = [("", "Noto Sans"); 5];
                    Resvg::with_fonts(fonts.iter().map(|(_, b)| b.clone()), &generic, "Noto Sans")
                } else {
                    Resvg::new(&Fonts::System)
                };
                let one = |c: &Case| {
                    let svg = document(&c.body, c.root, c.size);
                    let tree = resvg.tree(svg.as_bytes())?;
                    Ok((resvg.render(svg.as_bytes(), 1.0)?.img, placed_glyphs(&tree)))
                };
                cases.iter().map(one).collect::<Vec<Result<_, String>>>()
            })
            .map_err(|e| e.to_string())?;
        let images = in_turn(shots.len(), &work.join("shots"), |i, work| {
            chrome.render_injected(&shots[i], &inject, work).map(|x| x.0)
        })?;
        let doms = in_turn(files.len(), &work.join("dom"), |i, work| measure(&chrome, &files[i], &[], work))?;
        let resvg = resvg.join().map_err(|_| "働き手が落ちた".to_string())?;
        let mut images = images.into_iter();
        let mut next = || images.next().ok_or("絵の数が合わない");
        let (mut out, mut strangers) = (Vec::new(), Vec::new());
        for ((c, resvg), dom) in cases.iter().zip(resvg).zip(doms) {
            for f in dom.texts.iter().flat_map(|t| &t.fonts).filter(|f| web && !f.web) {
                strangers.push(format!("{}：{}", c.name, f.post_script));
            }
            let chrome = next()?;
            let rec = match c.rec {
                Rec::Body(_) => Some(next()?),
                _ => None,
            };
            out.push(Seen { resvg, chrome, rec, dom });
        }
        if !strangers.is_empty() {
            return Err(format!("Chrome が、注ぎ込んでいない書体で描いた：{}", strangers.join("・")));
        }
        Ok((out, chrome.version.clone()))
    })
}

/// 並べた 1 枚を作る（行の見出し・resvg・推奨・Chrome）。
fn sheet(
    title: &str,
    note: &str,
    cases: &[(&Case, &Seen)],
    imgs: &Path,
    out: &Path,
    work: &Path,
) -> Result<(), String> {
    const LABEL: u32 = 330;
    let widest = cases.iter().map(|(c, _)| c.size.0).max().unwrap_or(0);
    let width = LABEL + 3 * (widest + 14) + 16;
    let escape = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;");
    let mut h = format!(
        "<!doctype html><html lang=\"ja\"><head><meta charset=\"utf-8\"><style>\
         body{{margin:0;background:#fff;color:#111;font:13px/1.45 'Hiragino Sans';width:{width}px}}\
         h1{{font-size:20px;margin:10px 12px 2px}}p{{margin:0 12px 8px;color:#555}}\
         .r{{display:flex;border-top:1px solid #ccc}}.l{{width:{}px;padding:4px 6px 4px 12px;align-self:center}}\
         .c{{width:{widest}px;margin:1px 7px}}.c img{{display:block}}.h{{font-weight:700;font-size:14px}}\
         .g{{background:#e3f4e3}}</style></head><body><h1>{}</h1><p>{}</p>\
         <div class=\"r h\"><div class=\"l\"></div><div class=\"c\">今の Kura（resvg）</div>\
         <div class=\"c g\">推奨</div><div class=\"c\">Chrome</div></div>",
        LABEL - 18,
        escape(title),
        escape(note)
    );
    // 高さ：見出しと説明の分は多めに取り、あとで白い余りを切る
    let mut height = 150u32;
    for (c, _) in cases {
        let img = |tag: &str| format!("<img src=\"{}\">", file_url(&imgs.join(format!("{}-{tag}.png", c.name))));
        let rec = match c.rec {
            Rec::Chrome => "chrome",
            Rec::Resvg => "resvg",
            Rec::Body(_) => "rec",
        };
        let _ = write!(
            h,
            "<div class=\"r\"><div class=\"l\">{}</div><div class=\"c\">{}</div><div class=\"c g\">{}</div><div class=\"c\">{}</div></div>",
            escape(&c.label),
            img("resvg"),
            img(rec),
            img("chrome")
        );
        height += c.size.1.max(48) + 3;
    }
    h.push_str("</body></html>");
    std::fs::create_dir_all(work).map_err(|e| e.to_string())?;
    let work = work.canonicalize().map_err(|e| e.to_string())?;
    let page = work.join("sheet.html");
    std::fs::write(&page, h).map_err(|e| e.to_string())?;
    let (img, _) = Chrome::find()?.shoot(&page, width.max(800), height, &work)?;
    let row = img.w as usize * 4;
    let blank = |y: usize| img.px[y * row..(y + 1) * row].iter().all(|b| *b == 255);
    let used = (0..img.h as usize).rev().find(|y| !blank(*y)).map_or(1, |y| y as u32 + 8);
    write_png(out, &img.crop(img.w, used.min(img.h)))
}

fn write_all(cases: &[Case], seen: &[Seen], imgs: &Path) -> Result<(), String> {
    std::fs::create_dir_all(imgs).map_err(|e| e.to_string())?;
    let blank =
        |c: &Case| Rgba { w: c.size.0, h: c.size.1, px: [255, 220, 220, 255].repeat((c.size.0 * c.size.1) as usize) };
    for (c, s) in cases.iter().zip(seen) {
        let save = |tag: &str, i: &Rgba| write_png(&imgs.join(format!("{}-{tag}.png", c.name)), i);
        save("resvg", s.resvg.as_ref().map(|r| &r.0).unwrap_or(&blank(c)))?;
        save("chrome", &s.chrome)?;
        if let Some(r) = &s.rec {
            save("rec", r)?;
        }
    }
    Ok(())
}

/// 調べもの：フォルダの SVG（この道具が書いた形：幅と高さが整数で、根のすぐ下に中身がある）を描いて測り、JSON の行で出す。
pub fn run_dir(dir: &Path) -> Result<(), String> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(|e| format!("{}：{e}", dir.display()))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "svg"))
        .collect();
    files.sort();
    let chrome = Chrome::find()?;
    chrome.guard.check(files.len() * 2)?;
    let work = std::env::temp_dir().join(format!("sumie-m5-{}", std::process::id()));
    let resvg = Resvg::new(&Fonts::System);
    let inject = Inject { antialiased: true, ..Inject::default() };
    let mut shots = Vec::new();
    let mut resvg_json = Vec::new();
    for f in &files {
        let svg = std::fs::read(f).map_err(|e| e.to_string())?;
        let tree = resvg.tree(&svg).map_err(|e| format!("{}：{e}", f.display()))?;
        write_png(&f.with_extension("resvg.png"), &resvg.render(&svg, 1.0)?.img)?;
        shots.push(Shot { svg: inject.insert(&svg)?, px: Resvg::size(&tree), css: Resvg::css_size(&tree) });
        let placed: Vec<String> = placed_glyphs(&tree)
            .iter()
            .map(|t| {
                let g: Vec<String> = t
                    .iter()
                    .map(|p| {
                        format!(
                            "[{},{},{},{:.3},{:.3}]",
                            quote(&p.text),
                            quote(&p.post_script),
                            p.glyph,
                            p.at.0,
                            p.at.1
                        )
                    })
                    .collect();
                format!("[{}]", g.join(","))
            })
            .collect();
        resvg_json.push(placed.join(","));
    }
    let lines = in_turn(files.len(), &work, |i, work| {
        let (f, name) = (&files[i], files[i].file_stem().unwrap_or_default().to_string_lossy());
        let (img, _) = chrome.render_injected(&shots[i], &inject, work)?;
        write_png(&f.with_extension("chrome.png"), &img)?;
        let d = doc_json(&name, &measure(&chrome, f, &[], &work.join("dom"))?, true);
        Ok(format!("{},\"resvg\":[{}]}}", &d[..d.len() - 1], resvg_json[i]))
    });
    let _ = std::fs::remove_dir_all(&work);
    let lines = lines?;
    std::fs::write(dir.join("result.jsonl"), lines.join("\n") + "\n").map_err(|e| e.to_string())?;
    println!("{} 枚を描いて {} に書いた", files.len(), dir.join("result.jsonl").display());
    Ok(())
}

pub(crate) fn run(set: &Set, out: &Path, root: &Path, filter: Option<&str>) -> Result<(), String> {
    let cases: Vec<Case> = (set.cases)().into_iter().filter(|c| filter.is_none_or(|f| c.name.contains(f))).collect();
    if cases.is_empty() {
        return Err("当てはまる試しがない".into());
    }
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let work = root.join(format!("local/probe/work-{}-{}", set.id, std::process::id()));
    std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;
    // 書体の写しがあるので、途中で誤りになっても作業フォルダを残さない
    let done = run_in(set, &cases, out, root, filter, &work);
    let _ = std::fs::remove_dir_all(&work);
    done
}

fn run_in(set: &Set, cases: &[Case], out: &Path, root: &Path, filter: Option<&str>, work: &Path) -> Result<(), String> {
    let imgs = root.join("local/decide").join(set.id);
    let (seen, version) = draw(set, cases, out, work)?;
    write_all(cases, &seen, &imgs)?;
    // m6 は書体が決まっているので、箱と、測って決めた式（問いの説明）も表に載せる
    let more = !set.faces.is_empty();
    let mut md = set.head.replace("{version}", &version);
    for (q, title, note) in set.questions {
        let group: Vec<(&Case, &Seen)> = cases.iter().zip(&seen).filter(|(c, _)| c.q == *q).collect();
        if group.is_empty() {
            continue;
        }
        sheet(&format!("{q}：{title}"), note, &group, &imgs, &imgs.join(format!("{q}.png")), &work.join("sheet"))?;
        let _ = write!(md, "\n## {q} {title}\n\n");
        if more && !note.is_empty() {
            let _ = write!(md, "{note}\n\n");
        }
        let _ = writeln!(
            md,
            "| 試し | 何を見るか | 推奨 | resvg：書体 ｜ 位置 | Chrome：書体 ｜ 位置{} |\n|---|---|---|---|---|",
            if more { " ｜ 箱" } else { "" }
        );
        for (c, s) in group {
            let r = match &s.resvg {
                Ok((_, g)) => format!("{} ｜ {}", resvg_fonts(g), resvg_starts(g)),
                Err(e) => format!("断る：{e}"),
            };
            let rec = match c.rec {
                Rec::Chrome => "Chrome",
                Rec::Resvg => "resvg",
                Rec::Body(_) => "どちらとも違う",
            };
            let boxes = if more { format!(" ｜ {}", dom_boxes(&s.dom)) } else { String::new() };
            let _ = writeln!(
                md,
                "| `{}` | {} | {rec} | {r} | {} ｜ {}{boxes} |",
                c.name,
                c.label.replace('|', "\\|"),
                dom_fonts(&s.dom),
                dom_starts(&s.dom)
            );
        }
    }
    if filter.is_some() {
        let part = root.join(format!("local/probe/{}-filter.md", set.id));
        std::fs::write(&part, md).map_err(|e| e.to_string())?;
        println!("{} を書いた（絞り込み）", part.display());
        return Ok(());
    }
    std::fs::write(out.join("README.md"), md).map_err(|e| e.to_string())?;
    println!("{}・{} を書いた", out.join("README.md").display(), imgs.display());
    Ok(())
}
