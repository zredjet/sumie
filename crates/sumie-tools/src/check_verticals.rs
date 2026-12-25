//! `check-verticals`：縦書きの送りと原点の照らし（M6 の単位 V1）。縦の表（`vhea`・`vmtx`・`VORG`）のある書体の全部の字形を、sumie・手元の
//! `hb-shape`・仕様から別に書いた読み（testkit の `font_gen::vert`）で読んで比べる。
//!
//! `check-verticals [--fonts system|<dir>] [--list <道の一覧>] [--filter <ファイル名の一部>] [--jobs N] [--out <file>]`
//!
//! - `hb-shape` は出力だけを使い、コードは読まない。字形の番号を私用の字に写した `cmap` を付けた、一時の書体に縦書きで組ませる
//!   （`fvar` は渡さないので、既定の実体。可変の縦の差分は、Chrome と同じく sumie が使わないため、比べる相手がない）
//! - 送りは同じ数、`VORG` の書体は原点も同じ数であること。`glyf` の書体は、sumie の上の余白に字形の頭の yMax を足した数が `hb-shape` の
//!   原点と同じであること（sumie の箱の上の端は、頭の yMax でなく点の箱から作る。違う字形の数と最大の差を出す）
//! - USE_MY_METRICS の部品のある複合の字形の原点に、`hb-shape` は部品の値を使う（Chrome は使わない）。一時の書体ではこの印を消すので、
//!   受ける違いはない
//! - 箱の上の端・送り・原点は、別に書いた読みとも照らす。可変の書体は、軸の端と間でも
//! - 値に効く表と 1 em の大きさが全部同じ書体（TTC の名前だけの違いなど）は 1 度だけ照らし、飛ばした数を出す。輪郭の表がない書体（`hvgl`
//!   など）と、`VORG` のない `CFF ` の書体（`hb-shape` は上の余白を使わず、箱を送りの真ん中に置く。手元にはない）は、送りと `VORG` だけを
//!   照らす。`glyf` の書体の `VORG` は、`hb-shape` が見てしまうので渡さない
//! - 読めない書体・sumie が飛ばした書体・縦の表が壊れている書体があれば、誤り（手元にはない。壊れの見分け方を本体と別に書いた読みが両方とも誤れば、ここで見つかる）
//!
//! 結果は手元（`local/`）だけに置き、リポジトリに入れない。

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use skrifa::raw::TableProvider as _;
use skrifa::{FontRef, GlyphId, MetadataProvider as _, Tag};
use sumie::fuzzing::{Check, VarAsk, VertUnits, font_verticals};
use sumie::{FontKey, FontSource};
use sumie_testkit::font_gen::naive::{Answer, varied};
use sumie_testkit::font_gen::naive_var::{Ask, Counts, VarFace};
use sumie_testkit::font_gen::vert::{Units, VertFace, top_of};
use sumie_testkit::font_gen::{FontBuilder, cmap, cmap12};

use crate::inject::face_count;
use crate::oracle::{SYSTEM_FONT_DIRS, font_files};

/// 字形の番号を写す、私用の字の始まり（65,534 個まで。最後の 2 つは字でない符号位置）。
const FIRST: u32 = 0xf_0000;
const MOST: u16 = 65_534;
/// 照らすときの文字の大きさと、書体の上と下の高さ（px）。
const AT: (f64, [f64; 2]) = (100.0, [80.0, 20.0]);

/// `glyf` の、複合の字形の部品の USE_MY_METRICS の印を全部消したもの。
fn without_my_metrics(font: &FontRef<'_>) -> Option<Vec<u8>> {
    let table = |tag: &[u8; 4]| font.table_data(Tag::new(tag)).map(|d| d.as_bytes());
    let (loca, mut glyf) = (table(b"loca")?, table(b"glyf")?.to_vec());
    let long = font.head().ok()?.index_to_loc_format() != 0;
    let word = |d: &[u8], at: usize| d.get(at..at + 2).map(|b| usize::from(u16::from_be_bytes([b[0], b[1]])));
    let at = |g: usize| match long {
        true => Some(word(loca, 4 * g)? << 16 | word(loca, 4 * g + 2)?),
        false => Some(word(loca, 2 * g)? * 2),
    };
    for g in 0..usize::from(font.maxp().ok()?.num_glyphs()) {
        let Some((from, to)) = at(g).zip(at(g + 1)) else { continue };
        if to <= from || word(&glyf, from).is_none_or(|n| n < 0x8000) {
            continue;
        }
        let mut part = from + 10;
        while let Some(flags) = word(&glyf, part) {
            glyf[part] &= !2;
            let numbers = if flags & 1 != 0 { 4 } else { 2 };
            let matrix = if flags & 8 != 0 { 2 } else { 0 } + if flags & 0x40 != 0 { 4 } else { 0 };
            part += 4 + numbers + matrix + if flags & 0x80 != 0 { 8 } else { 0 };
            if flags & 0x20 == 0 {
                break;
            }
        }
    }
    Some(glyf)
}

/// 輪郭を `glyf` から読む書体か。
fn quadratic(font: &FontRef<'_>) -> bool {
    [b"glyf", b"loca"].iter().all(|t| font.table_data(Tag::new(t)).is_some())
}

/// `hb-shape` の答え：字形の番号の順に、縦の送りと、原点の高さ。
fn hb_shape(font: &FontRef<'_>, glyphs: u16) -> Result<Vec<(i32, i32)>, String> {
    let n = glyphs.min(MOST);
    // 縦の値に効く表だけを写す（基本の 4 つは、組み立て器のものを置き換える）
    let mut b = FontBuilder::new(1000, &[(0, 0)]);
    let quadratic = quadratic(font);
    for tag in [b"head", b"maxp", b"hhea", b"hmtx", b"OS/2", b"vhea", b"vmtx", b"VORG", b"glyf", b"loca", b"CFF "] {
        if tag == b"VORG" && quadratic {
            continue;
        }
        if let Some(d) = font.table_data(Tag::new(tag)) {
            b = b.table(tag, d.as_bytes().to_vec());
        }
    }
    if let Some(glyf) = without_my_metrics(font) {
        b = b.table(b"glyf", glyf);
    }
    if font.table_data(Tag::new(b"CFF ")).is_some() {
        b = b.version(b"OTTO");
    }
    b = b.table(b"cmap", cmap(&[(3, 10, cmap12(12, &[[FIRST, FIRST + u32::from(n) - 1, 0]]))]));
    let name = format!("check-verticals-{}-{:?}", std::process::id(), std::thread::current().id());
    let (file, text) = (std::env::temp_dir().join(format!("{name}.ttf")), std::env::temp_dir().join(name));
    let chars: String = (0..u32::from(n)).filter_map(|g| char::from_u32(FIRST + g)).collect();
    std::fs::write(&file, b.build()).and_then(|()| std::fs::write(&text, chars)).map_err(|e| e.to_string())?;
    let out = Command::new("hb-shape")
        .args(["--direction=ttb", "--output-format=json", "--no-glyph-names", "--shapers=ot"])
        .arg(format!("--text-file={}", text.display()))
        .arg(&file)
        .output();
    let _ = (std::fs::remove_file(&file), std::fs::remove_file(&text));
    let out = out.map_err(|e| format!("hb-shape：{e}"))?;
    let json = crate::json::Json::parse(String::from_utf8_lossy(&out.stdout).trim())?;
    let list = json.arr();
    let num = |g: &crate::json::Json, k: &str| g.get(k).and_then(crate::json::Json::num).unwrap_or(0.0) as i32;
    if list.len() != usize::from(n) || list.iter().enumerate().any(|(k, g)| num(g, "g") != k as i32) {
        return Err(format!("hb-shape の字形が {} 個（{n} 個のはず）か、番号の順でない", list.len()));
    }
    Ok(list.iter().map(|g| (-num(g, "ay"), -num(g, "dy"))).collect())
}

/// 字形の頭に書いてある yMax（描くもののない字形は 0）。
fn head_top(font: &FontRef<'_>, g: u16) -> i32 {
    let (Ok(loca), Ok(glyf)) = (font.loca(None), font.glyf()) else { return 0 };
    let glyph = loca.get_glyf(GlyphId::from(g), &glyf).ok().flatten();
    glyph.map_or(0, |g| i32::from(g.y_max()))
}

/// 照らしの答え。
#[derive(Debug, Default)]
struct Tally {
    faces: usize,
    glyphs: usize,
    /// 値の決まり方ごとの字形の数
    kinds: BTreeMap<&'static str, usize>,
    /// 点の箱の上の端が、頭の yMax と違う字形の数と、最大の差（1 em の比）。書体ごと
    taller: Vec<(String, usize, f64)>,
    /// 可変の書体の、軸の値の組と字形の数
    moved: (usize, usize),
    wrong: Vec<String>,
}

impl Tally {
    fn join(&mut self, o: Tally) {
        self.faces += o.faces;
        self.glyphs += o.glyphs;
        o.kinds.into_iter().for_each(|(k, n)| *self.kinds.entry(k).or_default() += n);
        self.taller.extend(o.taller);
        self.moved = (self.moved.0 + o.moved.0, self.moved.1 + o.moved.1);
        self.wrong.extend(o.wrong);
    }
}

/// 書体 1 つ。
fn check_face(name: &str, data: &Arc<Vec<u8>>, index: u32) -> Result<Tally, String> {
    let font = FontRef::from_index(data, index).map_err(|e| e.to_string())?;
    let glyphs = font.maxp().map_err(|e| e.to_string())?.num_glyphs();
    let upem = f64::from(font.head().map_err(|e| e.to_string())?.units_per_em());
    let hb = hb_shape(&font, glyphs)?;
    let naive = VertFace::open(data, index).ok_or("別に書いた読みが開けない")?;
    let var = VarFace::open(data, index);
    let quadratic = quadratic(&font);
    let source = FontSource { key: FontKey([0; 32]), data: data.clone() };
    let mut t = Tally { faces: 1, ..Tally::default() };

    // 既定の実体と、可変の書体なら軸の端と間
    let place = |f: &dyn Fn([f64; 3]) -> f64| Ask {
        settings: font
            .axes()
            .iter()
            .map(|a| (a.tag().to_be_bytes(), f([a.min_value(), a.default_value(), a.max_value()].map(f64::from))))
            .collect(),
        optical: false,
        ..Ask::default()
    };
    let mut asks = vec![place(&|a| a[1])];
    if var.is_some() {
        asks.extend([place(&|a| a[0]), place(&|a| a[2]), place(&|a| a[1] + (a[2] - a[1]) * 0.37)]);
        t.moved.0 = asks.len() - 1;
    }
    let list: Vec<VarAsk<'_>> = asks
        .iter()
        .map(|a| VarAsk {
            weight: a.weight,
            stretch: a.stretch,
            style: (0, 0.0),
            size: a.size,
            optical: a.optical,
            substitute: false,
            settings: &a.settings,
        })
        .collect();
    let (mut broken, mut taller) = (None, (0, 0.0f64));
    let out = font_verticals(&source, Some(index), &list, 0..65_536, AT, &sumie::Never, &mut |a| {
        broken = a.broken;
        let g = a.glyph;
        let mut wrong = |what: String| t.wrong.push(format!("{name}#{index} 字形 {g}・組 {}：{what}", a.ask));
        let units = match a.units {
            VertUnits::FromHeights => Units::FromHeights,
            VertUnits::At { advance, origin } => Units::At(advance.into(), origin.into()),
            VertUnits::OverInk { advance, bearing } => Units::OverInk(advance.into(), bearing.into()),
        };
        // 別に書いた読み
        let coords = var.as_ref().map(|v| v.coords(&asks[a.ask])).unwrap_or_default();
        let moved = coords.iter().any(|c| *c != 0);
        let mut counts = Counts::default();
        let outline = varied(data, index, g, &mut |g, points, contours| match &var {
            Some(v) if moved => v.moves(&mut counts, g, points, contours, &coords),
            _ => Some(vec![(0.0, 0.0); points.len()]),
        });
        let top = if let Answer::Outline(path) = &outline { top_of(path) } else { 0.0 };
        let want = naive.place(g, AT.0, AT.1, top).unwrap_or([f64::NAN; 2]);
        let near = |k: usize| (a.placed[k] - want[k]).abs() <= 1e-9 * (1.0 + want[k].abs());
        if naive.units.get(usize::from(g)) != Some(&units) || a.top != top || !near(0) || !near(1) {
            wrong(format!("{units:?}・{:?}（上の端 {}）、別に書いた読みは {want:?}（{top}）", a.placed, a.top));
        }
        if a.ask > 0 {
            t.moved.1 += 1;
            return;
        }
        // `hb-shape`
        t.glyphs += 1;
        let Some(&(advance, origin)) = hb.get(usize::from(g)) else {
            *t.kinds.entry("hb-shape に渡せない番号（別に書いた読みとだけ照らす）").or_default() += 1;
            return;
        };
        let (kind, own, same) = match units {
            Units::FromHeights => ("縦の表がない", None, true),
            Units::At(_, y) => ("VORG", Some(y), y == i64::from(origin)),
            Units::OverInk(..) if !quadratic => ("glyf も VORG もない（送りだけ）", None, true),
            Units::OverInk(_, bearing) => {
                let y = bearing + i64::from(head_top(&font, g));
                ("箱の上の端 ＋ 余白", Some(y), y == i64::from(origin))
            }
        };
        *t.kinds.entry(kind).or_default() += 1;
        let own_advance = match units {
            Units::FromHeights => None,
            Units::At(v, _) | Units::OverInk(v, _) => Some(v),
        };
        if !same || own_advance.is_some_and(|v| v != i64::from(advance)) {
            wrong(format!("送り {own_advance:?}・原点 {own:?}、hb-shape は {advance}・{origin}"));
        }
        let gap = (a.top - f64::from(head_top(&font, g)) / upem).abs();
        if quadratic && gap > 1e-6 {
            taller = (taller.0 + 1, taller.1.max(gap));
        }
    });
    if taller.0 > 0 {
        t.taller.push((format!("{name}#{index}"), taller.0, taller.1));
    }
    if let Some(tag) = broken {
        t.wrong.push(format!("{name}#{index}：縦の表が壊れている（{}）", String::from_utf8_lossy(&tag)));
    }
    // sumie が飛ばした書体は、1 度も呼ばれない
    let all = u64::from(glyphs) * asks.len() as u64;
    if out.check != Check::Ok || out.faces != 1 || out.glyphs as u64 != all {
        let (faces, read) = (out.faces, out.glyphs);
        t.wrong.push(format!("{name}#{index}：{:?}。書体 {faces}・字形 {read}（{all} のはず）を読んだ", out.check));
    }
    Ok(t)
}

pub fn run(args: &[String]) -> Result<(), String> {
    use crate::corpus::{arg, check_args, num_arg};
    check_args(args, &["--fonts", "--list", "--filter", "--jobs", "--out"], &[], 0)?;
    let mut files = match (arg(args, "--list"), arg(args, "--fonts")) {
        (Some(_), Some(_)) => return Err("--fonts と --list は一緒に使えない".into()),
        (Some(list), None) => {
            let text = std::fs::read_to_string(list).map_err(|e| format!("{list}：{e}"))?;
            text.lines().filter(|l| !l.is_empty()).map(PathBuf::from).collect()
        }
        (None, None | Some("system")) => font_files(&SYSTEM_FONT_DIRS.map(PathBuf::from)),
        (None, Some(d)) if Path::new(d).is_dir() => font_files(&[PathBuf::from(d)]),
        (None, Some(d)) => return Err(format!("--fonts は system かフォルダ（{d} がない）")),
    };
    if let Some(part) = arg(args, "--filter") {
        files.retain(|p| p.file_name().is_some_and(|n| n.to_string_lossy().contains(part)));
    }
    let (mut work, mut none, mut again, mut t) = (Vec::new(), 0usize, 0usize, Tally::default());
    for path in &files {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let data = Arc::new(std::fs::read(path).map_err(|e| format!("{name}：{e}"))?);
        let mut seen = BTreeSet::new();
        for index in 0..face_count(&data) {
            let Ok(font) = FontRef::from_index(&data, index) else {
                t.wrong.push(format!("{name}#{index}：表の一覧が読めない"));
                continue;
            };
            let at = |tag: &[u8; 4]| {
                font.table_data(Tag::new(tag)).map(|d| (d.as_bytes().as_ptr() as usize, d.as_bytes().len()))
            };
            let vertical = [at(b"vhea"), at(b"vmtx"), at(b"VORG")];
            if vertical.iter().all(Option::is_none) {
                none += 1;
                continue;
            }
            // 値に効く表と数が全部同じ書体は 1 度だけ
            let (Ok(head), Ok(maxp)) = (font.head(), font.maxp()) else {
                t.wrong.push(format!("{name}#{index}：head か maxp が読めない"));
                continue;
            };
            let numbers = (head.units_per_em(), head.index_to_loc_format(), maxp.num_glyphs());
            let shapes = [b"glyf", b"loca", b"CFF ", b"fvar", b"avar", b"gvar", b"hmtx", b"hhea"].map(at);
            if seen.insert((vertical, numbers, shapes)) {
                work.push((name.clone(), data.clone(), index));
            } else {
                again += 1;
            }
        }
    }
    println!("縦の表のない書体 {none}・前の書体と表が全部同じ書体 {again}（どちらも照らさない）");
    let jobs = num_arg::<usize>(args, "--jobs", 4)?.max(1);
    let (next, results) = (AtomicUsize::new(0), Mutex::new(Vec::new()));
    std::thread::scope(|s| {
        for _ in 0..jobs {
            s.spawn(|| {
                while let Some((k, (name, data, index))) =
                    Some(next.fetch_add(1, Ordering::Relaxed)).and_then(|k| Some((k, work.get(k)?)))
                {
                    let t = check_face(name, data, *index)
                        .unwrap_or_else(|e| Tally { wrong: vec![format!("{name}#{index}：{e}")], ..Tally::default() });
                    results.lock().unwrap_or_else(|e| e.into_inner()).push((k, t));
                }
            });
        }
    });
    let mut results = results.into_inner().unwrap_or_else(|e| e.into_inner());
    results.sort_by_key(|(k, _)| *k);
    results.into_iter().for_each(|(_, one)| t.join(one));
    println!("書体 {}・字形 {}", t.faces, t.glyphs);
    t.kinds.iter().for_each(|(kind, n)| println!("{n:>9} {kind}"));
    let taller: Vec<_> = t.taller.iter().map(|(at, n, most)| format!("{at} {n}（最大 {most:.4} em）")).collect();
    let n: usize = t.taller.iter().map(|x| x.1).sum();
    println!("{n:>9} 点の箱の上の端が頭の yMax と違う：{}", taller.join("・"));
    println!("可変の書体の軸の値の組 {}・字形 {}（別に書いた読みとだけ照らす）", t.moved.0, t.moved.1);
    println!("違い {}", t.wrong.len());
    t.wrong.iter().take(10).for_each(|w| println!("  {w}"));
    if let Some(out) = arg(args, "--out") {
        std::fs::write(out, t.wrong.join("\n")).map_err(|e| format!("{out}：{e}"))?;
    }
    if t.wrong.is_empty() && t.faces > 0 {
        Ok(())
    } else {
        Err("違いがあるか、照らした書体がない".into())
    }
}
