//! `glyph-shape`：字の型（M5 の単位 P）を、`<path>` の `d` に書き出す。文字のある SVG を描けるようになる前に、Chrome の `<text>` と
//! 絵で比べるためのもの。
//!
//! 標準入力の 1 行に、書体の道・書体の番号・字・合成の斜体と太字の量（16.16）・em から描く座標への線形の変形（a b c d。y は下が
//! 正なので、ふつうの字は `大きさ 0 0 -大きさ`）・原点（x y）を、タブで区切って書く。標準出力の 1 行に、その字の型の輪を返す
//! （寄せない字は `-`、描くものがなければ空の行）。

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::{BufRead, Write};
use std::sync::Arc;

use sumie::fuzzing::{Check, GlyphShapeInput, font_face_info, font_glyph, glyph_shape};
use sumie::{FontKey, FontLimits, FontSet, FontSource};

pub fn run(args: &[String]) -> Result<(), String> {
    if !args.is_empty() {
        return Err("glyph-shape は引数を取らない（標準入力に 1 行ずつ書く）".into());
    }
    let mut sets: BTreeMap<String, FontSet> = BTreeMap::new();
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    for (n, line) in std::io::stdin().lock().lines().enumerate() {
        let line = line.map_err(|e| e.to_string())?;
        let d = shape(&mut sets, &line).map_err(|e| format!("{} 行目：{e}", n + 1))?;
        writeln!(out, "{d}").map_err(|e| e.to_string())?;
    }
    out.flush().map_err(|e| e.to_string())
}

fn shape(sets: &mut BTreeMap<String, FontSet>, line: &str) -> Result<String, String> {
    let f: Vec<&str> = line.split('\t').collect();
    let [path, index, text, slant, bold, a, b, c, d, x, y] = f.as_slice() else {
        return Err(format!("欄が 11 でない（{}）", f.len()));
    };
    let num = |s: &str| s.parse::<f64>().map_err(|e| format!("{s}：{e}"));
    let int = |s: &str| s.parse::<i32>().map_err(|e| format!("{s}：{e}"));
    if !sets.contains_key(*path) {
        let data = std::fs::read(path).map_err(|e| format!("{path}：{e}"))?;
        let source = FontSource { data: Arc::new(data), key: FontKey([0; 32]) };
        let set = FontSet::new(&[source], &FontLimits::DEFAULT, &sumie::Never).map_err(|e| format!("{path}：{e:?}"))?;
        sets.insert((*path).to_owned(), set);
    }
    let set = &sets[*path];
    let index: u32 = index.parse().map_err(|e| format!("{index}：{e}"))?;
    let face = (0..).map_while(|i| font_face_info(set, i).map(|f| (i, f))).find(|(_, f)| f.index == index);
    let face = face.ok_or(format!("{path} に書体 {index} がない"))?.0;
    let ch = text.chars().next().ok_or("字がない")?;
    let glyph = font_glyph(set, face, ch).ok_or(format!("{path}#{index} に {ch} がない"))?;
    let input = GlyphShapeInput {
        face,
        glyph,
        slant: int(slant)?,
        bold: int(bold)?,
        linear: [num(a)?, num(b)?, num(c)?, num(d)?],
        origin: [num(x)?, num(y)?],
    };
    let mut out = String::new();
    let mut first = false;
    let r = glyph_shape(set, &input, &mut |p| match p {
        None => {
            if !out.is_empty() {
                out.push('Z');
            }
            first = true;
        }
        Some([x, y]) => {
            let _ = write!(out, "{}{x} {y}", if first { 'M' } else { 'L' });
            first = false;
        }
    })
    .map_err(|e| format!("{e:?}"))?;
    if let Check::Violation(what) = r.check {
        return Err(format!("{ch}：{what}（輪 {:?}・点 {:?}）", r.loops, r.points));
    }
    if r.place.is_none() {
        return Ok("-".into());
    }
    if !out.is_empty() {
        out.push('Z');
    }
    Ok(out)
}
