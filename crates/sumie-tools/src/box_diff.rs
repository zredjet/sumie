//! `box-diff`：`text` の外接矩形（M5 の単位 T。clip-path・mask・filter・グラデーション・pattern の割合の基準になる箱）を、Chrome の
//! getBBox と照らす。
//!
//! 渡した SVG（か、[`crate::box_cases`] が作る軸の表と種つきの乱数の文書）を、同じ書体で sumie と Chrome に組ませ、文書の `text` ごとに
//! 箱の 4 つの辺を比べる。`use` の写しは、Chrome の影の木の箱を測れないので見ない（写しの倍率の効きは、`use` でなく自分の変形で見る）。

use std::path::{Path, PathBuf};

use resvg::usvg::roxmltree::Document;
use sumie::fuzzing::{TextBox, text_boxes};

use crate::chrome_dom::{DomDoc, in_turn, measure};
use crate::corpus::{arg, check_args, num_arg};
use crate::gate_fonts::GateFonts;
use crate::oracle::Chrome;

/// 照らす文書 1 つ。
pub struct Case {
    pub name: String,
    pub svg: Vec<u8>,
}

/// `text` 1 つの比べ。
struct Pair {
    text: String,
    ours: Option<[f64; 4]>,
    theirs: Option<[f64; 4]>,
    template: bool,
}

impl Pair {
    /// 辺の差の最大（片方にだけ箱があれば無限）。
    fn gap(&self) -> f64 {
        match (self.ours, self.theirs) {
            (Some(a), Some(b)) => a.iter().zip(b).map(|(x, y)| (x - y).abs()).fold(0.0, f64::max),
            (None, None) => 0.0,
            _ => f64::INFINITY,
        }
    }

    /// 比べる大きさの目安（Chrome の箱は f32 なので、遠い所では目盛りが粗い）。
    fn near(&self) -> f64 {
        let far = self.theirs.into_iter().flatten().fold(0.0, |m: f64, v| m.max(v.abs()));
        0.002 + far * 1e-6
    }
}

/// 1 つの文書の答え。
enum Outcome {
    Pairs(Vec<Pair>),
    /// sumie が断った
    Refused(String),
}

/// 組んで測る。
fn compare(chrome: &Chrome, fonts: &GateFonts, case: &Case, work: &Path) -> Result<Outcome, String> {
    let give = fonts.sumie();
    let doc = match sumie::parse(&case.svg, &give.parse, &sumie::Never) {
        Ok(d) => d,
        Err(e) => return Ok(Outcome::Refused(format!("{e:?}"))),
    };
    if let Err(e) = doc.estimate_build(&give.resources, &sumie::Never) {
        return Ok(Outcome::Refused(format!("{e:?}")));
    }
    let mut boxes: Vec<TextBox> = Vec::new();
    let set = give.resources.fonts.ok_or("書体がない")?;
    text_boxes(&doc, set, &mut |b| boxes.push(b)).map_err(|e| format!("{}：{e:?}", case.name))?;
    std::fs::create_dir_all(work).map_err(|e| e.to_string())?;
    let file = work.join("box.svg");
    std::fs::write(&file, fonts.chrome_copy(&case.svg)?).map_err(|e| e.to_string())?;
    let dom: DomDoc = measure(chrome, &file, &[], &work.join("dom"))?;
    let text = std::str::from_utf8(&case.svg).map_err(|e| e.to_string())?;
    let xml = Document::parse(text).map_err(|e| format!("{}：{e}", case.name))?;
    let places: Vec<u64> =
        xml.descendants().filter(|n| n.tag_name().name() == "text").map(|n| n.range().start as u64).collect();
    if places.len() != dom.texts.len() {
        return Err(format!("{}：text の数が違う（{} と {}）", case.name, places.len(), dom.texts.len()));
    }
    let mut pairs = Vec::new();
    for b in boxes.iter().filter(|b| !b.copy) {
        let i =
            places.iter().position(|p| *p == b.position).ok_or(format!("{}：位置 {} がない", case.name, b.position))?;
        let [x, y, w, h] = dom.texts[i].bbox;
        let theirs = (w != 0.0 || h != 0.0).then_some([x, y, x + w, y + h]);
        pairs.push(Pair { text: dom.texts[i].text.clone(), ours: b.bounds, theirs, template: b.template });
    }
    Ok(Outcome::Pairs(pairs))
}

fn show(b: Option<[f64; 4]>) -> String {
    b.map_or("なし".into(), |b| b.map(|v| format!("{v:.3}")).join(" "))
}

/// `box-diff <in.svg>…｜--axes｜--random N [--seed N] [--fonts system|<dir>] [--list N] [--keep <dir>]`
pub fn run(args: &[String]) -> Result<(), String> {
    const VALUES: [&str; 5] = ["--random", "--seed", "--fonts", "--list", "--keep"];
    check_args(args, &VALUES, &["--axes"], usize::MAX)?;
    let fonts = GateFonts::parse(arg(args, "--fonts").unwrap_or("system"))?.ok_or("--fonts none では測れない")?;
    let mut cases = Vec::new();
    let mut skip = false;
    for a in args {
        let value = std::mem::replace(&mut skip, VALUES.contains(&a.as_str()));
        if !value && !a.starts_with("--") {
            let svg = std::fs::read(a).map_err(|e| format!("{a}：{e}"))?;
            cases.push(Case { name: a.clone(), svg });
        }
    }
    if args.iter().any(|a| a == "--axes") {
        cases.extend(crate::box_cases::axes());
    }
    let random = num_arg(args, "--random", 0usize)?;
    cases.extend(crate::box_cases::random(num_arg(args, "--seed", 1u64)?, random));
    if cases.is_empty() {
        return Err("照らす文書がない（ファイルか --axes か --random）".into());
    }
    let chrome = Chrome::find()?;
    chrome.guard.check(cases.len())?;
    if let Some(dir) = arg(args, "--keep").map(PathBuf::from) {
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        for c in &cases {
            let name = Path::new(&c.name).file_stem().map_or(c.name.clone(), |s| s.to_string_lossy().into_owned());
            std::fs::write(dir.join(format!("{name}.svg")), &c.svg).map_err(|e| e.to_string())?;
        }
    }
    let list = num_arg(args, "--list", 20usize)?;
    println!("{}・文書 {}", fonts.about, cases.len());
    let work = std::env::temp_dir().join(format!("sumie-box-{}", std::process::id()));
    let got = in_turn(cases.len(), &work, |i, work| compare(&chrome, &fonts, &cases[i], work));
    let _ = std::fs::remove_dir_all(&work);
    let mut far: Vec<(f64, &Case, Pair)> = Vec::new();
    let (mut texts, mut refused) = (0usize, 0usize);
    for (case, outcome) in cases.iter().zip(got?) {
        match outcome {
            Outcome::Refused(why) => {
                refused += 1;
                if list > 0 && refused <= list {
                    println!("断り {}：{why}", case.name);
                }
            }
            Outcome::Pairs(pairs) => {
                texts += pairs.len();
                far.extend(pairs.into_iter().filter(|p| p.gap() > p.near()).map(|p| (p.gap(), case, p)));
            }
        }
    }
    far.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (gap, case, p) in far.iter().take(list) {
        let place = if p.template { "・型紙の中" } else { "" };
        println!(
            "差 {gap:.3} {}{place}：{:?}\n  sumie  {}\n  Chrome {}",
            case.name,
            p.text.trim(),
            show(p.ours),
            show(p.theirs)
        );
    }
    println!("text {texts}・違い {}・断った文書 {refused}", far.len());
    if far.is_empty() { Ok(()) } else { Err(format!("外接矩形が違う text：{}", far.len())) }
}
