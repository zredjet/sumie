//! 文字の関門に渡す書体（m5-plan.md §5.1）：同じ書体・同じ総称の割り当て・同じ「指定がないときの書体」を、sumie・resvg・
//! Chrome の 3 つに渡す。足りない字の代わりの書体を探す順は、sumie と Chrome が同じ（代わりの並び）で、resvg だけは自分の探し方をする
//! （例：Yellowtail にない U+2012 は、前の 2 つが Noto Serif、resvg が Amiri）。
//!
//! - 試験の書体（`--fonts <フォルダ>`。集まり X1）：フォルダの書体だけを使い、Chrome へは処理命令で注ぎ込む
//!   （[`crate::inject`]）。写しの家の並びからはほかの名前を外し、末に「指定がないときの書体」とフォルダの順の全部を足す。どの
//!   書体にもない字は、Chrome だけがシステムの書体で描く（既知の差）
//! - システムの書体（`--fonts system`。集まり X2）：Kura と同じフォルダと順と総称の割り当て。Chrome へは
//!   `antialiased`（字の太らせを切る。A8）と、総称と既定の書体だけを注ぎ込む。それより先の代わりの書体は Chrome が選ぶ
//!
//! 絵を撮るとき（[`GateFonts::shoot`]）は DOM でも測り、Chrome が本当に使った書体を報告に書く（[`Used`]）：渡した書体で描けるはずの文を
//! ほかの書体で描いていたら誤り、resvg と違う書体になったら要約に並べる。関門（`compare-sumie`）は撮らず、撮影済みの絵と、そのときの
//! 書体の記録を使う。
//!
//! 渡したもの（書体のバイト列と順・割り当て・注ぎ込む CSS）から印（[`GateFonts::mark`]）を作り、報告と写しの鍵に入れる：書体が
//! 1 つでも違えば、前の回の絵も数も使わない。システムの書体の関門だけは、印に機械の様子（[`machine`]）も入れる。試験の書体の関門の印には
//! 入れない：sumie と resvg は渡した書体だけで描き、Chrome の絵は撮ったときのものを使い続けるので、macOS を更新しても比べられる
//! （ADR-268 (4)）。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::chrome_dom::{DomDoc, measure};
use crate::image::Rgba;
use crate::inject::{Inject, Shot, WebFace, faces_from};
use crate::oracle::{Chrome, FontFile, Fonts, KURA_GENERIC, Resvg, font_files};

/// 試験の書体の総称の割り当て（resvg の試験の書体から選んだもの）。
const TEST_GENERIC: [(&str, &str); 5] = [
    ("serif", "Noto Serif"),
    ("sans-serif", "Noto Sans"),
    ("cursive", "Yellowtail"),
    ("fantasy", "Sedgwick Ave Display"),
    ("monospace", "Noto Mono"),
];

/// 試験の書体の印に機械の様子を入れていた前の印と、いまの印の組（いま・前）。撮り直せない絵（`local/compare/sumie-m5-p2-1`。
/// macOS 26.7（25G229）で撮った）を、機械の様子が変わっても使うため。書体か注ぎ込み方が変われば「いま」の側が変わり、使われなくなる。
const OLD_MARKS: [(&str, &str); 1] = [(TEST_MARK, "b8b0ff58fd2eb573")];

/// 試験の書体（`tests/fonts/resvg`）の印。
pub const TEST_MARK: &str = "125d07f90a277894";

/// Chrome が使った書体（PostScript の名前。名前の順）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Used {
    /// 渡した書体（システムの書体の関門では、使った書体のすべて）
    pub given: Vec<String>,
    /// 試験の書体の関門で、渡していない書体（どの試験の書体にもない字を描いた、システムの書体）。`data:` で埋め込んだ SVG に文字が
    /// あれば、どちらの関門でも [`EMBEDDED`]（別の文書なので、注ぎ込みも書体の確かめも届かない）
    pub other: Vec<String>,
}

/// sumie に渡すもの（書体を渡さない関門は [`SumieInput::no_fonts`]）。
#[derive(Clone, Copy)]
pub struct SumieInput<'a> {
    pub parse: sumie::ParseOptions<'static>,
    pub resources: sumie::Resources<'a>,
}

impl SumieInput<'static> {
    /// 今までの関門と同じ（既定の読みの設定と、画像のデコーダだけ）。
    pub fn no_fonts() -> SumieInput<'static> {
        SumieInput { parse: sumie::ParseOptions::DEFAULT, resources: crate::decoder::resources() }
    }
}

/// sumie に渡す書体の集まりと、総称・既定の書体の割り当て。
pub struct SumieFonts {
    pub set: sumie::FontSet,
    /// 集まりを作った時間（ファイルを読む分は入れない）
    pub set_ms: f64,
    style: sumie::StyleDefaults<'static>,
}

impl SumieFonts {
    /// `--fonts` の値から（`none` なら `None`）。関門と違って、総称に当てる書体がないフォルダや、同じ家の名前の書体が重なる
    /// フォルダ（書体の爆弾）も受ける。集まりを断られたら、その誤りを内側に返す。
    pub fn parse(s: &str) -> Result<Option<Result<SumieFonts, sumie::Error>>, String> {
        let fonts = Fonts::parse(s)?;
        if matches!(fonts, Fonts::None) {
            return Ok(None);
        }
        let files = read_files(&fonts.dirs())?;
        if files.is_empty() {
            return Err("--fonts：書体がない".into());
        }
        Ok(Some(SumieFonts::load(&files, matches!(fonts, Fonts::System))))
    }

    fn load(files: &[FontFile], system: bool) -> Result<SumieFonts, sumie::Error> {
        let generic: &'static [(&str, &str); 5] = if system { &KURA_GENERIC } else { &TEST_GENERIC };
        let sources: Vec<sumie::FontSource> = files
            .iter()
            .map(|(_, b)| sumie::FontSource { key: sumie::FontKey(*blake3::hash(b).as_bytes()), data: b.clone() })
            .collect();
        let started = std::time::Instant::now();
        let set = sumie::FontSet::new(&sources, &sumie::FontLimits::DEFAULT, &sumie::Never)?;
        let set_ms = started.elapsed().as_secs_f64() * 1e3;
        let one = |i: usize| std::slice::from_ref(&generic[i].1);
        let families = sumie::GenericFamilies {
            serif: one(0),
            sans_serif: one(1),
            cursive: one(2),
            fantasy: one(3),
            monospace: one(4),
            // macOS の SF の名前
            system_ui: if system { &[".SF NS"] } else { &[] },
            math: if system { &["STIX Two Math"] } else { &[] },
        };
        // 代わりの並びは、Chrome への注ぎ込みと同じに「指定がないときの書体 → フォルダの順」（後ろは、並びのあとに sumie が見る集まりの順）
        let style = sumie::StyleDefaults {
            font_family: generic[0].1,
            generic: families,
            fallback: one(0),
            ..sumie::StyleDefaults::USVG
        };
        Ok(SumieFonts { set, set_ms, style })
    }

    /// sumie に渡すもの。
    pub fn sumie(&self) -> SumieInput<'_> {
        SumieInput {
            parse: sumie::ParseOptions { style: self.style, ..sumie::ParseOptions::DEFAULT },
            resources: crate::decoder::resources().and_fonts(&self.set),
        }
    }
}

/// 1 枚だけ描く・測るときの resvg。フォルダの書体なら、総称と「指定がないときの書体」を文字の関門・sumie と同じに当てる（Kura の割り当ての
/// ままでは、Times も Arial もないフォルダで、名指しのない字を黙って描かない）。
pub fn resvg_for(fonts: &Fonts) -> Result<Resvg, String> {
    match fonts {
        Fonts::Dir(_) => {
            let files = read_files(&fonts.dirs())?;
            if files.is_empty() {
                return Err("--fonts：書体がない".into());
            }
            Ok(Resvg::with_fonts(files.into_iter().map(|(_, b)| b), &TEST_GENERIC, TEST_GENERIC[0].1))
        }
        _ => Ok(Resvg::new(fonts)),
    }
}

/// 関門に渡す書体。
pub struct GateFonts {
    /// 報告と写しの鍵に入れる印
    pub mark: String,
    /// 要約の頭に書く説明（書体の数・OS の版・印）
    pub about: String,
    pub resvg: Resvg,
    inject: Inject,
    sumie: SumieFonts,
}

impl GateFonts {
    /// `--fonts` の値から（`none` は何も渡さない今までの関門）。
    pub fn parse(s: &str) -> Result<Option<GateFonts>, String> {
        match Fonts::parse(s)? {
            Fonts::None => Ok(None),
            fonts => GateFonts::load(&fonts).map(Some),
        }
    }

    pub fn load(fonts: &Fonts) -> Result<GateFonts, String> {
        let system = matches!(fonts, Fonts::System);
        let generic: &'static [(&str, &str); 5] = if system { &KURA_GENERIC } else { &TEST_GENERIC };
        let files = read_files(&fonts.dirs())?;
        if files.is_empty() {
            return Err("--fonts：書体がない".into());
        }
        let default_family = generic[0].1.to_string();
        let generics = generic.iter().map(|(g, f)| (g.to_string(), f.to_string())).collect();
        let faces = if system { Vec::new() } else { faces_from(&files)? };
        if let Some((g, f)) = generic.iter().find(|(_, f)| !system && !faces.iter().any(|x| x.family == *f)) {
            return Err(format!("--fonts：{g} に当てる書体 {f} がフォルダにない"));
        }
        if let Some((a, b)) = same_key(&faces) {
            return Err(format!(
                "--fonts：{a} と {b} は家の名前と太さ・傾き・幅が同じで、Chrome がどちらを使うか決められない"
            ));
        }
        // 代わりの並び：指定がないときの書体、続けてフォルダの順
        let mut fallback = vec![default_family.clone()];
        for f in &faces {
            if !fallback.iter().any(|x| x.to_lowercase() == f.family.to_lowercase()) {
                fallback.push(f.family.clone());
            }
        }
        let inject = Inject { faces, system: Vec::new(), antialiased: true, generics, fallback, only_faces: !system };
        let mark = mark(&files, &inject, &machine_part(system));
        let what = if system { "システムの書体" } else { "試験の書体" };
        let about = format!(
            "{what} {} ファイル（この回の機械は macOS {}）・既定の書体 {default_family}・印 {mark}",
            files.len(),
            os_version()
        );
        let resvg = Resvg::with_fonts(files.iter().map(|(_, b)| b.clone()), generic, &default_family);
        let sumie =
            SumieFonts::load(&files, system).map_err(|e| format!("--fonts：sumie が集まりを作れない：{e:?}"))?;
        Ok(GateFonts { mark, about, resvg, inject, sumie })
    }

    /// 写しに書いた印 `mark` が、この書体の印か。
    pub fn same_mark(&self, mark: &str) -> bool {
        mark == self.mark || OLD_MARKS.iter().any(|(now, old)| *now == self.mark && *old == mark)
    }

    /// sumie に渡すもの。
    pub fn sumie(&self) -> SumieInput<'_> {
        self.sumie.sumie()
    }

    /// Chrome に渡す写し（書体を注ぎ込んだもの。絵を撮らずに DOM だけを測るときに使う）。
    pub fn chrome_copy(&self, svg: &[u8]) -> Result<Vec<u8>, String> {
        Ok(self.inject.document(svg)?.0)
    }

    /// Chrome で撮り、使われた書体を DOM で確かめる。文字のある文書だけに使う（ほかは、書体を渡さない関門と同じ撮り方）。
    /// 返すのは絵・撮った回数・使った書体。
    pub fn shoot(
        &self,
        chrome: &Chrome,
        svg: &[u8],
        px: (u32, u32),
        css: (f32, f32),
        work: &Path,
    ) -> Result<(Rgba, u32, Used), String> {
        let (svg, inject) = self.inject.document(svg)?;
        // 絵だけを撮って、測りで断られるのを避ける。並んだ働き手が、残りの回数を取り合わないように 1 つずつ
        static TWICE: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _twice = TWICE.lock().unwrap_or_else(|e| e.into_inner());
        chrome.guard.check(2)?;
        let (img, attempts) = chrome.render_injected(&Shot { svg, px, css }, &inject, work)?;
        let dom = measure(chrome, &work.join("shot.svg"), &["-webkit-font-smoothing"], &work.join("dom"))?;
        Ok((img, attempts, used(&dom, &inject)?))
    }
}

/// 埋め込んだ SVG の文字の印（[`Used::other`] に入れる）。
const EMBEDDED: &str = "（埋め込んだ SVG の文字：測れない）";

/// Chrome が、その場所に描く文（`use` の写しを含む）に使った書体。太らせが切れていないか、注ぎ込んだ書体の 1 つで全部の字を
/// 描ける文を、注ぎ込んでいない書体で描いていたら誤り。
fn used(dom: &DomDoc, inject: &Inject) -> Result<Used, String> {
    if let Some((f, s)) = dom.faces.iter().find(|(_, s)| s == "error") {
        return Err(format!("Chrome が注ぎ込んだ書体を読めない：{f}（{s}）"));
    }
    let mut out = Used::default();
    for t in dom.texts.iter().chain(&dom.copies).filter(|t| t.drawn) {
        if t.styles.first().is_none_or(|s| s != "antialiased") {
            return Err(format!("Chrome の字の太らせが切れていない：{}", t.text.trim()));
        }
        for f in &t.fonts {
            let given = f.web || !inject.only_faces;
            if !given && inject.faces.iter().any(|x| x.has_all(&t.text)) {
                return Err(format!("Chrome が注ぎ込んでいない書体で描いた：{}：{}", f.post_script, t.text.trim()));
            }
            let list = if given { &mut out.given } else { &mut out.other };
            let name = without_axes(&f.post_script);
            if !list.iter().any(|x| x == name) {
                list.push(name.to_string());
            }
        }
    }
    if dom.embedded > 0 {
        out.other.push(EMBEDDED.into());
    }
    out.given.sort();
    out.other.sort();
    Ok(out)
}

/// 可変の書体の名前から、Chrome が後ろに付けた軸の値（`_` と 4 文字の札と 16 進の値の並び。`Roboto_wght2BC0000_wdth` など）を
/// 落とす。
fn without_axes(name: &str) -> &str {
    let axis = |s: &str| {
        s.len() >= 4
            && s.is_char_boundary(4)
            && s[..4].bytes().all(|b| b.is_ascii_alphanumeric())
            && s[4..].bytes().all(|b| b.is_ascii_digit() || (b'A'..=b'F').contains(&b))
    };
    name.match_indices('_').find(|(i, _)| name[i + 1..].split('_').all(axis)).map_or(name, |(i, _)| &name[..i])
}

/// 家の名前（大文字と小文字を区別しない）と記述子の同じ 2 つの書体。傾きを書いていない書体（傾きの軸を持つ）は `normal` とみなす。
fn same_key(faces: &[WebFace]) -> Option<(&str, &str)> {
    let key = |f: &WebFace| {
        let kept: Vec<&str> = f.descriptors.split(';').filter(|d| *d != "font-style:normal").collect();
        (f.family.to_lowercase(), kept.join(";"))
    };
    let same = |a: &WebFace, b: &WebFace| key(a) == key(b);
    faces.iter().enumerate().find_map(|(i, a)| {
        faces[i + 1..].iter().find(|b| same(a, b)).map(|b| (a.post_script.as_str(), b.post_script.as_str()))
    })
}

/// 書体のファイル（道と中身。Kura と同じ順）。
fn read_files(dirs: &[PathBuf]) -> Result<Vec<FontFile>, String> {
    font_files(dirs)
        .into_iter()
        .map(|p| std::fs::read(&p).map(|b| (p.clone(), Arc::new(b))).map_err(|e| format!("{}：{e}", p.display())))
        .collect()
}

/// 印に入れる機械の様子（システムの書体の関門だけ。試験の書体なら空）。
fn machine_part(system: bool) -> String {
    if system { machine() } else { String::new() }
}

/// 印：書体のバイト列と順・注ぎ込む中身と割り当て・[`machine_part`]。渡した書体の置き場所（道）は入れない。
fn mark(files: &[FontFile], inject: &Inject, machine: &str) -> String {
    let mut h = blake3::Hasher::new();
    for (_, b) in files {
        h.update(blake3::hash(b).as_bytes());
    }
    h.update(inject.mark().as_bytes());
    h.update(machine.as_bytes());
    h.finalize().to_hex()[..16].to_string()
}

/// 渡していないが、Chrome の選ぶ代わりの書体を変えうるもの：macOS の版・言語の並び・ほかの書体のフォルダのファイル（道と
/// 大きさ）。
fn machine() -> String {
    let languages = std::process::Command::new("/usr/bin/defaults").args(["read", "-g", "AppleLanguages"]).output();
    let mut out = os_version();
    out.extend(languages.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()));
    let mut dirs = vec![PathBuf::from("/Library/Fonts")];
    dirs.extend(std::env::var_os("HOME").map(|h| Path::new(&h).join("Library/Fonts")));
    let assets = std::fs::read_dir("/System/Library/AssetsV2").into_iter().flatten().flatten().map(|e| e.path());
    dirs.extend(assets.filter(|p| p.to_string_lossy().contains("MobileAsset_Font")));
    let mut files = Vec::new();
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            match e.metadata() {
                Ok(m) if m.is_dir() => dirs.push(e.path()),
                Ok(m) => files.push(format!("\n{}\0{}", e.path().display(), m.len())),
                Err(_) => {}
            }
        }
    }
    files.sort();
    out + &files.concat()
}

/// macOS の版（わからなければ `不明`）。
fn os_version() -> String {
    let get = |k: &str| {
        let out = std::process::Command::new("/usr/bin/sw_vers").arg(k).output().ok()?;
        Some(String::from_utf8_lossy(&out.stdout).trim().to_string()).filter(|s| !s.is_empty())
    };
    match (get("-productVersion"), get("-buildVersion")) {
        (Some(v), Some(b)) => format!("{v}・{b}"),
        _ => "不明".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::oracle::faces_used;

    #[test]
    fn the_mark_follows_the_bytes_and_the_settings() {
        let file = |p: &str, b: &[u8]| (PathBuf::from(p), Arc::new(b.to_vec()));
        let inject = Inject { antialiased: true, ..Inject::default() };
        let mark = |f: &[FontFile], i: &Inject| super::mark(f, i, "m");
        let base = mark(&[file("a", b"1"), file("b", b"2")], &inject);
        assert_eq!(base, mark(&[file("x", b"1"), file("y", b"2")], &inject), "置き場所には依らない");
        assert_ne!(base, mark(&[file("a", b"2"), file("b", b"1")], &inject), "順に依る");
        assert_ne!(base, mark(&[file("a", b"12"), file("b", b"")], &inject));
        assert_ne!(base, super::mark(&[file("a", b"1"), file("b", b"2")], &inject, "n"), "機械の様子に依る");
        let serif = Inject { fallback: vec!["Times".into()], ..inject.clone() };
        assert_ne!(base, mark(&[file("a", b"1"), file("b", b"2")], &serif), "既定の書体に依る");
    }

    /// 撮り直せない文字の絵を使い続ける（ADR-268 (4)）：試験の書体の印は機械の様子に依らず、前の印の写しも受ける。書体か注ぎ込み方を
    /// 変えてここが落ちたら、前の絵はもう同じ条件の絵でない（印を書き直して通さず、絵をどうするかを決める）。
    #[test]
    fn old_text_shots_stay_usable() {
        let dir = crate::corpus::workspace_root().join("tests/fonts/resvg");
        let gate = GateFonts::parse(&dir.display().to_string()).unwrap().unwrap();
        assert_eq!(gate.mark, TEST_MARK);
        assert!(gate.same_mark(&gate.mark) && gate.same_mark(OLD_MARKS[0].1));
        assert!(!gate.same_mark("0123456789abcdef"));
        let other = GateFonts { mark: "ほかの書体".into(), ..gate };
        assert!(!other.same_mark(OLD_MARKS[0].1), "書体が変われば、前の絵を使わない");
        assert!(machine_part(false).is_empty() && !machine_part(true).is_empty());
    }

    /// どの名前にも当たらない字は、sumie でも Chrome への注ぎ込みと同じ「指定がないときの書体」で描く（集まりの初めの書体でなく）。
    #[test]
    fn names_that_are_missing_fall_back_to_the_default_family() {
        use sumie::fuzzing::{FontQuery, FontSlope, font_picks};
        let dir = crate::corpus::workspace_root().join("tests/fonts/resvg");
        let gate = GateFonts::parse(&dir.display().to_string()).unwrap().unwrap();
        assert_eq!(gate.inject.fallback[0], TEST_GENERIC[0].1);
        let query = FontQuery {
            families: &[("No Such Family", true)],
            weight: 400.0,
            stretch: 100.0,
            slope: FontSlope::Normal,
            language: "",
            text: &['a', '\u{2012}'],
        };
        let mut faces = Vec::new();
        font_picks(&gate.sumie.set, &gate.sumie.style, &[query], &mut |_, p| faces.push(p.face as usize)).unwrap();
        let files = read_files(&[dir]).unwrap();
        let serif = files.iter().position(|(p, _)| p.ends_with("NotoSerif-Regular.ttf")).unwrap();
        assert!(!faces.is_empty() && faces.iter().all(|&f| f == serif), "{faces:?} {serif}");
    }

    #[test]
    fn a_font_that_was_not_given_is_seen() {
        let face = |family: &str, chars: &str| WebFace::for_test(family, chars);
        let font = |name: &str, web: bool| crate::chrome_dom::DomFont {
            family: name.into(),
            post_script: name.into(),
            web,
            glyphs: 1,
        };
        let text = |text: &str, fonts: Vec<_>, smoothing: &str| crate::chrome_dom::DomText {
            text: text.into(),
            drawn: true,
            length: 0.0,
            bbox: [0.0; 4],
            chars: Vec::new(),
            styles: vec![smoothing.into()],
            fonts,
        };
        let doc = |t: &str, fonts: Vec<_>, smoothing: &str| DomDoc {
            texts: vec![text(t, fonts, smoothing)],
            copies: Vec::new(),
            faces: Vec::new(),
            embedded: 0,
        };
        let x1 = Inject { faces: vec![face("A", "abc"), face("B", "漢")], only_faces: true, ..Inject::default() };
        let both = || vec![font("Z", false), font("B", true), font("A", true)];
        let got = used(&doc("a漢字", both(), "antialiased"), &x1).unwrap();
        assert_eq!((got.given, got.other), (vec!["A".to_string(), "B".to_string()], vec!["Z".to_string()]));
        assert!(used(&doc("a \n b", both(), "antialiased"), &x1).unwrap_err().contains("Z"));
        assert!(used(&doc("a", vec![font("A", true)], "auto"), &x1).is_err());
        let x2 = used(&doc("a", both(), "antialiased"), &Inject::default()).unwrap();
        assert_eq!((x2.given.len(), x2.other.len()), (3, 0));
        // `use` の写しも見る。その場所に描かない文は見ない
        let mut copied = doc("a", both(), "antialiased");
        copied.copies = std::mem::take(&mut copied.texts);
        assert!(used(&copied, &x1).is_err());
        copied.copies[0].drawn = false;
        assert_eq!(used(&copied, &x1).unwrap(), Used::default());
        for (name, base) in [
            ("RobotoFlex-Regular_opsz280000_wght2BC0000_GRADFF380000_wdth", "RobotoFlex-Regular"),
            ("A_B-Regular_wght", "A_B-Regular"),
            ("Party_LET-Plain", "Party_LET-Plain"),
            ("HiraKakuProN-W3", "HiraKakuProN-W3"),
        ] {
            assert_eq!(without_axes(name), base);
        }
        // 同じ家と記述子の重なり
        assert!(same_key(&x1.faces).is_none());
        assert_eq!(same_key(&[face("A", ""), face("B", ""), face("a", "")]), Some(("A", "a")));
    }

    /// 総称・指定なし・名指し・ない名前・足りない字・一括の書き方・文書の `<style>` のどれでも、resvg と Chrome が同じ書体で描く
    /// （書体の名前が同じ。墨の大半も同じ）。
    #[test]
    #[ignore = "Chrome と tests/fonts/ が要る"]
    fn resvg_and_chrome_use_the_same_fonts() {
        let fonts = test_fonts();
        let chrome = Chrome::find().unwrap();
        let work = std::env::temp_dir().join(format!("sumie-gate-fonts-{}", std::process::id()));
        for (root, style, attrs) in [
            ("", "", ""),
            ("", "", "font-family=\"serif\""),
            ("", "", "font-family=\"monospace\""),
            ("", "", "font-family=\"Nothing, cursive\""),
            ("", "", "font-family=\"Nothing\""),
            ("", "", "font-family=\"Arial, system-ui\""),
            ("", "", "style='font-family:serif, monospace'"),
            ("", "", "style=\"font-family:/*x*/serif !important\""),
            ("", "", "style=\"font:italic 60px 'Noto Sans', serif\""),
            ("", "", "font-family=\"Noto&#32;Sans\" font-weight=\"900\""),
            ("font-family=\"sans-serif\"", "", ""),
            ("", "<style>svg{font-family:fantasy}</style>", ""),
            ("style=\"font-family:'Source Sans Pro'\"", "", ""),
            ("font-family=\"\"", "", ""),
            ("font-family=\"Source Sans 3\"", "", ""),
        ] {
            let svg = format!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"400\" height=\"100\" {root}>{style}<text x=\"10\" y=\"70\" font-size=\"60\" {attrs}>Hag5 Rxe</text></svg>"
            );
            let a = fonts.resvg.render(svg.as_bytes(), 1.0).unwrap().img;
            let names = faces_used(&fonts.resvg.tree(svg.as_bytes()).unwrap());
            let (b, _, used) = fonts.shoot(&chrome, svg.as_bytes(), (400, 100), (400.0, 100.0), &work).unwrap();
            let ink = a.px.chunks(4).filter(|p| p[3] > 0).count();
            let far = a.px.chunks(4).zip(b.px.chunks(4)).filter(|(p, q)| p[3].abs_diff(q[3]) > 128).count();
            assert_eq!(used.given, names.into_iter().map(|n| n.1).collect::<Vec<_>>(), "{root}{style}{attrs}");
            assert!(used.other.is_empty());
            assert!(ink > 1000 && far * 50 < ink, "{root}{style}{attrs}：墨 {ink}・違い {far}");
        }
        // `use` の側から受け継ぐ書体：渡した書体なら使った書体に出て、渡していない書体なら誤り
        let shoot = |entity: &str, using: &str| {
            let svg = format!(
                "<!DOCTYPE svg [<!ENTITY f \"{entity}\">]><svg xmlns=\"http://www.w3.org/2000/svg\" width=\"400\" height=\"100\"><defs><text id=\"a\" x=\"10\" y=\"70\" font-size=\"60\">Hag5 Rxe</text></defs>{using}</svg>"
            );
            fonts.shoot(&chrome, svg.as_bytes(), (400, 100), (400.0, 100.0), &work).map(|(_, _, used)| used.given)
        };
        for using in
            ["<use href=\"#a\" font-family=\"Noto Sans\"/>", "<g font-family=\"Noto Sans\"><use href=\"#a\"/></g>"]
        {
            assert_eq!(shoot("", using).unwrap(), ["NotoSans-Regular"], "{using}");
        }
        for using in
            ["<use href=\"#a\" font-family=\"&f;\"/>", "<use href=\"#a\" style=\"--f:Papyrus;font-family:var(--f)\"/>"]
        {
            let e = shoot("Papyrus", using).unwrap_err();
            assert!(e.contains("注ぎ込んでいない書体"), "{using}：{e}");
        }
        // `feImage` で引いた文字も見る。埋め込んだ SVG の文字は、測れないと印を付ける
        let e = shoot(
            "Papyrus",
            "<filter id=\"i\"><feImage href=\"#t\"/></filter><defs><text id=\"t\" x=\"10\" y=\"70\" font-size=\"60\" font-family=\"&f;\">Hag5</text></defs><rect width=\"400\" height=\"100\" filter=\"url(#i)\"/>",
        );
        assert!(e.unwrap_err().contains("注ぎ込んでいない書体"));
        let embedded = |inner: &str| {
            format!("<svg xmlns='http://www.w3.org/2000/svg' width='400' height='100'>{inner}</svg>").into_bytes()
        };
        let utf16 =
            |s: Vec<u8>| [0xff, 0xfe].into_iter().chain(s.into_iter().flat_map(|b| [b, 0])).collect::<Vec<u8>>();
        for (inner, seen) in [
            (embedded("<text y='50'>Hag</text>"), true),
            (utf16(embedded("<text y='50'>Hag</text>")), true),
            (embedded("<rect width='9' height='9'/>"), false),
        ] {
            // 外側に文字のない文書でも付く
            let svg = format!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"400\" height=\"100\"><image width=\"400\" height=\"100\" href=\"data:image/svg+xml;base64,{}\"/></svg>",
                sumie_testkit::png_stored::base64(&inner)
            );
            let (_, _, used) = fonts.shoot(&chrome, svg.as_bytes(), (400, 100), (400.0, 100.0), &work).unwrap();
            assert_eq!(used.other.iter().any(|o| o == EMBEDDED), seen, "{svg}");
        }
        let _ = std::fs::remove_dir_all(&work);
    }

    /// 手元の試験の書体（`SUMIE_TEST_FONTS` か `tests/fonts/resvg`）。
    fn test_fonts() -> GateFonts {
        let dir = std::env::var_os("SUMIE_TEST_FONTS")
            .map_or_else(|| crate::corpus::workspace_root().join("tests/fonts/resvg"), PathBuf::from);
        GateFonts::parse(&dir.display().to_string()).unwrap().unwrap()
    }

    /// 照合の集まりの、文字のある文書のすべてを撮り、使った書体を確かめて並べる（`--nocapture` で読む）。誤りが 1 つでもあれば落ちる。
    #[test]
    #[ignore = "Chrome と tests/fonts/ が要る。数分かかる"]
    fn every_text_document_uses_the_given_fonts() {
        let fonts = test_fonts();
        let chrome = Chrome::find().unwrap();
        let root = crate::corpus::workspace_root();
        let index = std::fs::read_to_string(root.join("corpus/index.jsonl")).unwrap();
        let files: Vec<String> = index
            .lines()
            .filter_map(|l| sumie_testkit::jsonl::Line::parse(l).ok())
            .filter_map(|l| l.get_str("path").map(str::to_string))
            .map(|p| format!("corpus/{p}"))
            .filter(|p| crate::corpus::features(&std::fs::read(root.join(p)).unwrap()).contains(&"text"))
            .collect();
        assert!(files.len() > 300, "{}", files.len());
        let work = std::env::temp_dir().join(format!("sumie-gate-text-{}", std::process::id()));
        let lines = crate::chrome_dom::in_turn(files.len(), &work, |i, work| {
            let svg = std::fs::read(root.join(&files[i])).map_err(|e| e.to_string())?;
            let Ok(tree) = fonts.resvg.tree(&svg) else {
                return Ok((false, format!("resvg が断る：{}", files[i])));
            };
            let mut names: Vec<String> = faces_used(&tree).into_iter().map(|n| n.1).collect();
            names.sort();
            let got = fonts.shoot(&chrome, &svg, Resvg::size(&tree), Resvg::css_size(&tree), work);
            Ok(match got {
                Err(e) => (true, format!("誤り：{}：{e}", files[i])),
                Ok((.., u)) if !u.other.is_empty() => {
                    (false, format!("渡していない書体：{}：{:?}・resvg {names:?}", files[i], u))
                }
                Ok((.., u)) if u.given != names => {
                    (false, format!("書体が違う：{}：Chrome {:?}・resvg {names:?}", files[i], u.given))
                }
                Ok(_) => (false, String::new()),
            })
        })
        .unwrap();
        let _ = std::fs::remove_dir_all(&work);
        for (_, l) in lines.iter().filter(|l| !l.1.is_empty()) {
            println!("{l}");
        }
        println!("{} 件・同じ書体 {}", lines.len(), lines.iter().filter(|l| l.1.is_empty()).count());
        assert!(lines.iter().all(|l| !l.0));
    }

    #[test]
    fn no_fonts_means_the_old_gate() {
        assert!(GateFonts::parse("none").unwrap().is_none());
        assert!(GateFonts::parse("/nonexistent").is_err());
    }
}
