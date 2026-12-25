//! `layout-diff --ink`：字形の絵の照らし。位置の照らし（DOM の、字の始まりと終わり）は、基の字に付く記号の絵の位置を見ない。そこで、sumie が置いた
//! 字形の輪郭をパスにした絵と、Chrome が同じ文を描いた絵を、画素で比べる。字は画面で [`LEAST`] px 以上にする：Chrome は、256 px を超える字を
//! 輪郭のまま塗るので、2 つの絵は、置いた所が同じならほとんど同じになる。
//!
//! 文は、合成済みの字にならない記号に、字の間・`textLength`・`rotate`・`dx`・`x`・要素の境・縮めた大文字・合成の斜体と太字を重ねたもの。

use super::retest::unadjusted;
use super::*;
use crate::image::{Rgba, write_png};
use crate::layout_flow::ink_text;
use sumie::fuzzing::InkGlyph;

/// 画面での 1 em の大きさの下限（px）。0.7 倍の縮めた大文字も、256 px を超える。
const LEAST: f64 = 380.0;
/// 絵の大きさの上限と、まわりの余白（px）。
const MOST: [f64; 2] = [3600.0, 2600.0];
const MARGIN: f64 = 12.0;
/// 画素の差（不透明度）と、その差を超えてよい画素の数：縁の塗り方の違いと、半画素までのずれは数えない。位置を決める表のない書体の記号は、字形の箱から
/// 置いた所を書体の単位の整数に丸めるので、1 単位（この大きさで 0.4 px ほど）まで Chrome とずれる。
const DEEP: u8 = 128;
/// 乱数の文の、字の横の伸び（`textLength`）の上限。伸ばすと、上の丸めのずれも同じだけ伸びて、半画素を超える。
const WIDEST: f64 = 2.0;
const FEW: usize = 24;
/// システムの書体の文のうち、代わりの書体か、その大きさが違う文のふだんの割合（種 1〜3 の 600 文で 49）。超えれば誤りにする（[`most`]）。
const SWAPPED: f64 = 49.0 / 600.0;

const LATIN: &[&str] = &[
    "x\u{323}",
    "q\u{301}",
    "m\u{308}\u{323}",
    "g\u{302}\u{301}",
    "b\u{327}",
    "K\u{30a}",
    "f\u{308}",
    "\u{ea}\u{323}\u{301}",
    "\u{436}\u{301}",
    "\u{3b7}\u{323}",
];
const KANA: &[&str] = &["\u{304b}\u{309a}", "\u{30bb}\u{309a}", "\u{30c4}\u{309a}", "\u{304b}\u{3099}", "x\u{323}"];
const THAI: &[&str] = &["\u{e01}\u{e35}\u{e48}", "\u{e1b}\u{e39}\u{e48}", "\u{e17}\u{e35}\u{e48}", "\u{e0d}\u{e38}"];
/// 書体の `morx` が字形を並べ替えるか挿す言葉。
const INSERTED: &[&str] =
    &["\u{e19}\u{e49}\u{e33}", "\u{e01}\u{e35}\u{e48}", "\u{e1b}\u{e39}\u{e48}", "\u{e17}\u{e33}"];
const DEVANAGARI: &[&str] = &[
    "\u{939}\u{93f}",
    "\u{915}\u{94d}\u{937}\u{93f}",
    "\u{930}\u{94d}\u{915}\u{93f}",
    "\u{92a}\u{94d}\u{930}\u{947}",
    "\u{928}\u{902}",
];
const MYANMAR: &[&str] = &[
    "\u{1019}\u{103c}",
    "\u{1000}\u{102d}\u{102f}",
    "\u{1000}\u{103c}\u{1031}\u{102c}\u{1004}\u{103a}\u{1038}",
    "\u{1005}\u{102c}",
];

/// 書体の並びと、記号の付いた言葉。
type Family = (&'static str, &'static [&'static str]);

const EMBEDDED: &[Family] = &[
    ("'Noto Sans','Mplus 1p'", LATIN),
    ("'Noto Serif','Noto Sans','Mplus 1p'", LATIN),
    ("'Source Sans Pro','Noto Sans','Mplus 1p'", LATIN),
    ("'Noto Mono','Noto Sans','Mplus 1p'", LATIN),
    ("'Mplus 1p','Noto Sans'", KANA),
];
const SYSTEM: &[Family] = &[
    ("Times", LATIN),
    ("Helvetica", LATIN),
    ("system-ui", LATIN),
    ("Arial", LATIN),
    ("'Times New Roman'", LATIN),
    ("'Helvetica Neue'", LATIN),
    ("Georgia", LATIN),
    ("Verdana", LATIN),
    ("Palatino", LATIN),
    ("Menlo", LATIN),
    ("Futura", LATIN),
    ("'Hiragino Sans'", KANA),
    ("Thonburi", THAI),
    ("Tahoma", THAI),
    ("Ayuthaya", INSERTED),
    ("'Devanagari Sangam MN'", DEVANAGARI),
    ("'Myanmar Sangam MN'", MYANMAR),
];

/// 文 1 つと、sumie の字形のパス・平行移動と絵の大きさ。
struct Picture {
    sample: Sample,
    paths: String,
    shift: [f64; 2],
    size: [u32; 2],
    /// いちばん大きい、字の横の伸び
    widest: f64,
    /// 太字を合成した字があるか
    bold: bool,
}

/// 要素に、位置の指定と宣言を 1 つか 2 つ書く。`count` は中の字の数。
fn adorn(r: &mut ChaCha, e: &mut Elem, count: usize) {
    let len = |r: &mut ChaCha| 1 + r.below(count as u64 + 1) as usize;
    for _ in 0..r.range(1, 2) {
        match r.below(16) {
            0 | 1 => e.letter = Some(number(r, -6.0, 12.0)),
            2 | 3 => (e.length, e.glyphs) = (Some(number(r, 20.0, 140.0)), r.chance(1, 2)),
            4 | 5 => e.lists[4] = (0..len(r)).map(|_| *r.pick(&[0.0, 30.0, -45.0, 90.0, 12.5]).unwrap()).collect(),
            6 => e.lists[2] = (0..len(r)).map(|_| number(r, -10.0, 15.0)).collect(),
            7 => e.lists[3] = (0..len(r)).map(|_| number(r, -10.0, 10.0)).collect(),
            8 => e.lists[0] = (0..len(r)).map(|i| 25.0 * i as f64 + number(r, 0.0, 9.0)).collect(),
            9 => e.anchor = Some(r.below(3) as u8),
            10 => {
                let one = r.pick(&["small-caps", "all-small-caps"]).unwrap();
                e.declare("font-variant-caps", one);
            }
            // 書体にない斜体と太字は、合成になる
            11 | 12 => e.declare("font-style", "italic"),
            13 => e.declare("font-weight", "700"),
            // 回してから、横だけ伸ばす
            14 => {
                e.lists[4] = (0..len(r)).map(|_| number(r, -60.0, 60.0)).collect();
                (e.length, e.glyphs) = (Some(number(r, 20.0, 110.0)), true);
            }
            _ => {
                let all = [("font-size-adjust", "0.6"), ("font-variant-position", "super"), ("font-kerning", "none")];
                let (name, value) = *r.pick(&all).unwrap();
                e.declare(name, value);
            }
        }
    }
}

fn picture(fonts: &Fonts, seed: u64, no: usize, families: &[Family]) -> Result<Picture, String> {
    let mut key = [0x1cu8; 32];
    key[..8].copy_from_slice(&seed.to_le_bytes());
    key[8..16].copy_from_slice(&(no as u64).to_le_bytes());
    let r = &mut ChaCha::chacha8(key);
    loop {
        let (family, words) = *r.pick(families).unwrap();
        let mut t = String::new();
        for _ in 0..r.range(1, 3) {
            t.push_str(r.pick(words).unwrap());
            t.push_str(r.pick(&["", "", "n", "A", " "]).unwrap());
        }
        let chars: Vec<char> = t.trim_end().chars().collect();
        let size = number(r, 10.0, 40.0);
        let mut root = Elem { families: Some(family.into()), size: Some(size), ..Elem::default() };
        adorn(r, &mut root, chars.len());
        if r.chance(2, 5) {
            // 基の字と記号の間も切る
            let at = r.below(chars.len() as u64) as usize;
            let mut inner = Elem { kids: vec![node(&chars[at..].iter().collect::<String>())], ..Elem::default() };
            if r.chance(1, 2) {
                adorn(r, &mut inner, chars.len() - at);
            }
            root.kids = vec![node(&chars[..at].iter().collect::<String>()), nest(inner)];
        } else {
            root.kids = vec![node(&chars.iter().collect::<String>())];
        }
        let s = ((LEAST + r.unit_f64() * 60.0) / size * 100.0).ceil() / 100.0;
        let matrix = match r.below(8) {
            0..4 => [s, 0.0, 0.0, s],
            4 => [s, 0.0, 0.0, 1.5 * s],
            5 => [-s, 0.0, 0.0, s],
            6 => [0.8 * s, 0.6 * s, -0.6 * s, 0.8 * s],
            _ => [s, 0.0, 0.4 * s, s],
        };
        let sample =
            Sample { name: format!("絵 {seed} の {no}"), root, matrix, transform: None, precise: false, aim: None };
        if let Some(p) = trace(fonts, sample)?.filter(|p| p.widest <= WIDEST) {
            return Ok(p);
        }
    }
}

/// sumie の並べた字形をパスにする。描くものがないか、絵が大きすぎれば、ない。
fn trace(fonts: &Fonts, sample: Sample) -> Result<Option<Picture>, String> {
    let w = sample.walk()?;
    let [ma, mb, mc, md] = sample.matrix;
    let (mut paths, mut sides) = (String::new(), [f64::MAX, f64::MAX, f64::MIN, f64::MIN]);
    let (mut widest, mut bold) = (1.0f64, false);
    ink_text(&fonts.set, &fonts.style, &w, sample.matrix, &mut |g: &InkGlyph<'_>| {
        let [a, b, c, d, e, f] = g.matrix;
        // `[a, b, c, d]` は、大きさ `size` で回してから、横だけ伸ばしたもの：面積の比は size² × 伸び、縦の行の長さは size
        let size = b.hypot(d);
        if size > 0.0 {
            widest = widest.max((a * d - b * c).abs() / (size * size));
        }
        // 傾けた輪郭を、傾けないペンで太らせるので、傾きは変形でなく点に入れる
        let coords: Vec<[f64; 2]> = g.coords.as_chunks::<2>().0.iter().map(|p| [p[0] + g.slant * p[1], p[1]]).collect();
        for p in &coords {
            let (x, y) = (a * p[0] + c * p[1] + e, b * p[0] + d * p[1] + f);
            let (x, y) = (ma * x + mc * y, mb * x + md * y);
            let old = sides;
            sides = [old[0].min(x), old[1].min(y), old[2].max(x), old[3].max(y)];
        }
        if g.verbs.is_empty() {
            return;
        }
        let _ = write!(paths, "<path transform=\"matrix({a} {b} {c} {d} {e} {f})\"");
        if g.bold > 0.0 {
            bold = true;
            let _ = write!(paths, " stroke=\"#000\" stroke-width=\"{}\"", g.bold);
        }
        paths.push_str(" d=\"");
        let mut coords = coords.as_flattened().iter();
        for v in g.verbs {
            let (letter, count) = match v {
                0 => ('M', 2),
                1 => ('L', 2),
                2 => ('Q', 4),
                3 => ('C', 6),
                _ => ('Z', 0),
            };
            paths.push(letter);
            for v in coords.by_ref().take(count) {
                let _ = write!(paths, " {v}");
            }
        }
        paths.push_str("\"/>");
    })?;
    let (wide, high) = (sides[2] - sides[0] + 2.0 * MARGIN, sides[3] - sides[1] + 2.0 * MARGIN);
    if paths.is_empty() || wide > MOST[0] || high > MOST[1] {
        return Ok(None);
    }
    let shift = [(MARGIN - sides[0]).round(), (MARGIN - sides[1]).round()];
    Ok(Some(Picture { sample, paths, shift, size: [wide.ceil() as u32 + 1, high.ceil() as u32 + 1], widest, bold }))
}

impl Picture {
    /// Chrome に渡す 2 つの文書：文字のままと、sumie の字形のパス。
    fn docs(&self, fonts: &Fonts) -> [String; 2] {
        let (text, [x, y], [w, h]) = (self.sample.svg(), self.shift, self.size);
        let [a, b, c, d] = self.sample.matrix;
        let paths = format!("<g transform=\"matrix({a} {b} {c} {d} 0 0)\">{}</g>", self.paths);
        [(fonts.head(&text), text), (String::new(), paths)].map(|(head, body)| {
            format!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\">{head}\
                 <g transform=\"translate({x} {y})\">{body}</g></svg>"
            )
        })
    }
}

/// 不透明度の差が [`DEEP`] を超える画素の数と、2 つの絵の塗った画素の多い方。太字を合成した文（`bold`）では、1 画素までの縁のずれは数えない：Chrome は
/// 文字の太字の曲線を粗く割るので、曲線の内側が 0.5 px ほどずれる（ADR-255 (7) の既知の差。パスの線は細かく割る）。
fn apart(a: &Rgba, b: &Rgba, bold: bool) -> (usize, usize) {
    let alpha = |p: &Rgba| p.px.iter().skip(3).step_by(4).copied().collect::<Vec<u8>>();
    let (a, b, wide) = (alpha(a), alpha(b), a.w);
    let filled = |p: &[u8]| p.iter().filter(|&&v| v > 127).count();
    // 相手の、まわり 8 画素までの、いちばん近い濃さとの差
    let wide = wide as usize;
    let near = |v: u8, p: &[u8], i: usize| {
        let (x, y) = (i % wide, i / wide);
        let rows = (y.saturating_sub(1)..=y + 1).filter_map(|y| p.get(y * wide..(y + 1) * wide));
        rows.flat_map(|r| &r[x.saturating_sub(1)..(x + 2).min(wide)]).map(|&q| v.abs_diff(q)).min().unwrap_or(v)
    };
    let far = |i: usize| a[i].abs_diff(b[i]) > DEEP && (!bold || near(a[i], &b, i).max(near(b[i], &a, i)) > DEEP);
    let deep = (0..a.len().min(b.len())).filter(|&i| far(i)).count();
    (deep, filled(&a).max(filled(&b)))
}

/// Chrome の文字の絵と、sumie の字形のパスの絵を撮って比べる（[`apart`]）。大きく違えば、2 枚を `keep` に残す。
fn shoot(
    chrome: &Chrome,
    fonts: &Fonts,
    p: &Picture,
    work: &Path,
    keep: Option<&Path>,
) -> Result<(usize, usize), String> {
    std::fs::create_dir_all(work).map_err(|e| e.to_string())?;
    let [w, h] = p.size;
    let mut shots = Vec::new();
    for (doc, name) in p.docs(fonts).iter().zip(["chrome", "sumie"]) {
        let file = work.join(format!("{name}.svg"));
        std::fs::write(&file, doc).map_err(|e| e.to_string())?;
        shots.push(chrome.render(&file, w, h, (w as f32, h as f32), work)?.0);
    }
    let (deep, filled) = apart(&shots[0], &shots[1], p.bold);
    if let Some(k) = keep.filter(|_| deep > FEW) {
        for (shot, name) in shots.iter().zip(["chrome", "sumie"]) {
            write_png(&k.join(format!("{}-{name}.png", p.sample.name.replace(' ', ""))), shot)?;
        }
    }
    Ok((deep, filled))
}

/// `--ink`：文ごとに 2 枚撮って比べ、違えば、位置の照らしの理由を引く。
pub fn run(fonts: &Fonts, args: &[String], system: bool) -> Result<(), String> {
    let (count, seed) = (num_arg::<usize>(args, "--count", 200)?, num_arg::<u64>(args, "--seed", 1)?);
    let mut all = Vec::new();
    match arg(args, "--svg") {
        Some(files) => {
            for f in files.split(',') {
                for s in read_svg(Path::new(f))? {
                    let name = s.name.clone();
                    all.push(trace(fonts, s)?.ok_or(format!("{name}：描くものがないか、絵が大きすぎる"))?);
                }
            }
        }
        None => {
            for no in 0..count {
                all.push(picture(fonts, seed, no, if system { SYSTEM } else { EMBEDDED })?);
            }
        }
    }
    let chrome = Chrome::find()?;
    // 1 つに 2 枚（違ったものの測りは、これに足される）
    chrome.guard.check(all.len() * 2)?;
    let work = std::env::temp_dir().join(format!("sumie-ink-{}", std::process::id()));
    let keep = arg(args, "--keep").map(PathBuf::from);
    if let Some(k) = &keep {
        std::fs::create_dir_all(k).map_err(|e| e.to_string())?;
    }
    let shoot = |all: &[Picture]| {
        let shots = in_turn(all.len(), &work, |i, work| shoot(&chrome, fonts, &all[i], work, keep.as_deref()));
        let _ = std::fs::remove_dir_all(&work);
        shots
    };
    let shots = shoot(&all)?;
    let far: Vec<usize> = (0..all.len()).filter(|&i| shots[i].0 > FEW).collect();
    let samples: Vec<&Sample> = far.iter().map(|&i| &all[i].sample).collect();
    let texts = measure_all(&chrome, &samples, 1, fonts, &work.join("alone"))?;
    let _ = std::fs::remove_dir_all(&work);
    // 絵の違いの理由にしてよいのは、代わりの書体の違いと、代わりの書体に当てる `font-size-adjust` の倍率だけ：ほかの理由は字の位置のもので、記号の
    // 絵の違いを説明しない。倍率は、抜いて描けば合うことを確かめる
    let (mut swapped, mut sized, mut left) = (Vec::new(), Vec::new(), Vec::new());
    for (&i, d) in far.iter().zip(&texts) {
        let sample = &all[i].sample;
        // 送りのない記号の書体の違いは、字の位置に出ない
        let (ours, theirs) = font_names_of(fonts, &lay(fonts, &sample.walk()?, sample.matrix)?, d);
        match judge(fonts, sample, d)? {
            Verdict::Known(Reason::Fallback, _) => swapped.push(i),
            Verdict::Near(..) | Verdict::Known(Reason::Adjusted, _) if ours != theirs => swapped.push(i),
            Verdict::Near(..) => left.push((i, "字の位置は合う".into())),
            Verdict::Known(Reason::Adjusted, _) => {
                let name = format!("{}（font-size-adjust を抜いた形）", sample.name);
                match trace(fonts, Sample { name, ..unadjusted(sample) })? {
                    Some(p) => sized.push((i, p)),
                    None => left.push((i, "`font-size-adjust` を抜くと、絵が大きすぎる".into())),
                }
            }
            Verdict::Known(r, _) => left.push((i, format!("字の位置は {r:?}"))),
            Verdict::Bad(..) => left.push((i, "字の位置も違う".into())),
        }
    }
    let (at, plain): (Vec<usize>, Vec<Picture>) = sized.into_iter().unzip();
    let again = shoot(&plain)?;
    let differs = |&(_, s): &(usize, (usize, usize))| s.0 > FEW;
    let (bad, sized): (Vec<_>, Vec<_>) = at.into_iter().zip(again).partition(differs);
    left.extend(bad.into_iter().map(|(i, s)| (i, format!("`font-size-adjust` を抜いても、違う画素 {}", s.0))));
    let calm = shots.iter().map(|s| s.0).filter(|&n| n <= FEW).max().unwrap_or(0);
    println!(
        "{}：絵 {}：合った {}（違う画素は多くて {calm}）・代わりの書体が違う {}・`font-size-adjust` を抜けば合う {}・合わない {}",
        chrome.version,
        all.len(),
        all.len() - far.len(),
        swapped.len(),
        sized.len(),
        left.len()
    );
    left.sort_by_key(|&(i, _)| std::cmp::Reverse(shots[i].0));
    for &(i, ref how) in left.iter().take(num_arg::<usize>(args, "--list", 10)?) {
        let (deep, filled) = shots[i];
        println!(
            "-- {}：違う画素 {deep}（塗った画素 {filled}）・{how}\n   {}",
            all[i].sample.name,
            all[i].sample.svg()
        );
    }
    let most = most(if system { SWAPPED } else { 0.0 }, all.len());
    swapped.extend(sized.iter().map(|s| s.0));
    if arg(args, "--svg").is_some() {
        // 手で書いた文では、見ていないものを知らせる
        for &i in &swapped {
            println!("代わりの書体か、その大きさが違うので、そのままの絵は比べていない：{}", all[i].sample.name);
        }
    } else if swapped.len() > most {
        return Err(format!("代わりの書体か、その大きさの違う文が {}：ふだんの上限 {most} を超える", swapped.len()));
    }
    if left.is_empty() { Ok(()) } else { Err(format!("絵の合わない文が {}", left.len())) }
}
