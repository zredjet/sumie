//! 照合の相手（architecture.md §10）。
//!
//! - resvg 0.48.1（Kura と同じ feature：text だけ）を、Kura と同じ usvg の設定で描く：外の資源を読まない
//!   （`resources_dir: None`、画像の参照はすべて読まない）、ほかは `usvg::Options::default()`（既定の書体 Times New Roman・
//!   12・languages ["en"]・dpi 96）。大きさは Kura と同じく `tree.size().to_int_size()`（f32 の四捨五入・最小 1。ADR-78 (5)）。viewBox がなく幅・高さが
//!   ない（か %）の文書は、usvg 0.48.1 は中身の外接矩形の右下を大きさにする（`width`・`height` のない 50 × 50 の rect は
//!   50 × 50。100 × 100 ではない）。フォントは Kura と同じく `/System/Library/Fonts` とその `Supplemental` の ttf・otf・ttc
//!   を、道の名前の順に登録し、総称の書体は Times・Helvetica・Apple Chancery・Papyrus・Courier
//! - Chrome（検証用に版を決めた Chrome for Testing。[`Chrome::find`]）のヘッドレス。SVG を HTML の `<img>` で決めた大きさに置き（画像としての
//!   SVG は外の資源を読まない）、広い窓で撮って左上を切り出す。窓の幅はヘッドレスでは 500 より小さくできないため
//!   （ADR-52）。透明の背景・倍率 1・sRGB・GPU を使わないソフトウェアのラスタ化（`--disable-gpu`。機械の GPU と駆動の層で
//!   縁の値が変わらないように。ADR-57 (2)）。Chrome が SVG を読めないとき（壊れた画像の印を描く）は、`onerror` で窓の右下
//!   （切り出す領域の外）に印の色を塗り、それを見て誤りにする

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use resvg::tiny_skia;
use resvg::usvg::{self, fontdb};

use crate::image::{self, Rgba};

/// Kura の総称の書体（WebKit の macOS の既定。Kura の `kura_mac::fonts::macos_generic_families`）。
pub const KURA_GENERIC: [(&str, &str); 5] = [
    ("serif", "Times"),
    ("sans-serif", "Helvetica"),
    ("cursive", "Apple Chancery"),
    ("fantasy", "Papyrus"),
    ("monospace", "Courier"),
];

/// Kura のシステムのフォントのフォルダ（入れ子は見ない）。
pub const SYSTEM_FONT_DIRS: [&str; 2] = ["/System/Library/Fonts", "/System/Library/Fonts/Supplemental"];

/// フォントの選び方。
#[derive(Debug, Clone)]
pub enum Fonts {
    /// Kura と同じシステムのフォント
    System,
    /// フォントなし
    None,
    /// フォルダの中のフォント（名前の順。総称の書体は Kura と同じ）
    Dir(PathBuf),
}

impl Fonts {
    /// `system`・`none`・フォルダ。フォルダがない（`sytem` のような打ち間違い）なら誤り。
    pub fn parse(s: &str) -> Result<Fonts, String> {
        match s {
            "system" => Ok(Fonts::System),
            "none" => Ok(Fonts::None),
            d if Path::new(d).is_dir() => Ok(Fonts::Dir(PathBuf::from(d))),
            d => Err(format!("--fonts は system・none かフォルダ（{d} がない）")),
        }
    }

    /// 書体を読むフォルダ。
    pub fn dirs(&self) -> Vec<PathBuf> {
        match self {
            Fonts::System => SYSTEM_FONT_DIRS.iter().map(PathBuf::from).collect(),
            Fonts::None => Vec::new(),
            Fonts::Dir(d) => vec![d.clone()],
        }
    }
}

/// フォルダの ttf・otf・ttc（入れ子は見ない・シンボリックリンクと 1 GiB を超えるものは飛ばす）を道の名前の順に。
/// 拡張子は ASCII の大文字小文字を無視する。並べ方は道の文字列の比べ方（Kura の `fonts.rs` の `build` と同じ）。
pub fn font_files(dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for d in dirs {
        let Ok(rd) = std::fs::read_dir(d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            let Ok(m) = std::fs::symlink_metadata(&p) else { continue };
            let ext = p.extension().map(|x| x.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
            if m.is_file() && m.len() <= 1 << 30 && matches!(ext.as_str(), "ttf" | "otf" | "ttc") {
                out.push(p);
            }
        }
    }
    out.sort_by(|a, b| a.to_string_lossy().cmp(&b.to_string_lossy()));
    out
}

/// fontdb の集まりを作る（Kura の `SvgFonts::new` と同じ順と総称の書体）。
pub fn font_db(fonts: &Fonts) -> fontdb::Database {
    let files = font_files(&fonts.dirs()).into_iter().filter_map(|p| std::fs::read(p).ok().map(Arc::new));
    font_db_of(files, &KURA_GENERIC)
}

/// 渡した順の書体と、総称の割り当てから（`generic` は [`KURA_GENERIC`] と同じ並び）。
fn font_db_of(files: impl Iterator<Item = Arc<Vec<u8>>>, generic: &[(&str, &str); 5]) -> fontdb::Database {
    let mut db = fontdb::Database::new();
    db.set_serif_family(generic[0].1);
    db.set_sans_serif_family(generic[1].1);
    db.set_cursive_family(generic[2].1);
    db.set_fantasy_family(generic[3].1);
    db.set_monospace_family(generic[4].1);
    for bytes in files {
        db.load_font_source(fontdb::Source::Binary(bytes));
    }
    db
}

/// 書体のファイル（道と中身）。
pub type FontFile = (PathBuf, Arc<Vec<u8>>);

/// resvg の照合の相手。
pub struct Resvg {
    db: Arc<fontdb::Database>,
    /// 書体の指定がないときの書体（`None` は usvg の既定）
    default_family: Option<String>,
}

/// 描いた結果と、文字に使った書体（書体名の並び。重ならない）。
pub struct ResvgOut {
    pub img: Rgba,
    pub fonts_used: Vec<String>,
}

impl Resvg {
    pub fn new(fonts: &Fonts) -> Resvg {
        Resvg { db: Arc::new(font_db(fonts)), default_family: None }
    }

    /// 渡した順の書体・総称の割り当て・書体の指定がないときの書体で（文字の関門）。
    pub fn with_fonts(
        files: impl Iterator<Item = Arc<Vec<u8>>>,
        generic: &[(&str, &str); 5],
        default_family: &str,
    ) -> Resvg {
        Resvg { db: Arc::new(font_db_of(files, generic)), default_family: Some(default_family.to_string()) }
    }

    pub fn faces(&self) -> usize {
        self.db.len()
    }

    /// Kura と同じ usvg の設定。
    fn options(&self) -> usvg::Options<'static> {
        usvg::Options {
            resources_dir: None,
            image_href_resolver: usvg::ImageHrefResolver {
                resolve_data: Box::new(|_, _, _| None),
                resolve_string: Box::new(|_, _| None),
            },
            fontdb: self.db.clone(),
            ..self.style()
        }
    }

    fn style(&self) -> usvg::Options<'static> {
        let mut o = usvg::Options::default();
        if let Some(f) = &self.default_family {
            o.font_family.clone_from(f);
        }
        o
    }

    /// 木を作る（大きさを読むのにも使う）。
    pub fn tree(&self, svg: &[u8]) -> Result<usvg::Tree, String> {
        usvg::Tree::from_data(svg, &self.options()).map_err(|e| format!("usvg：{e}"))
    }

    /// 木を作り、usvg が描く木のために解こうとした画像の参照（`data:` の MIME の型か、外の参照の文字列）を並べる（画像は
    /// 読まない：Kura と同じに、どれも解かずに捨てる）。`Document::needs` の照らし（ADR-63 (1)）に使う。
    pub fn tree_with_images(&self, svg: &[u8]) -> Result<(usvg::Tree, Vec<String>), String> {
        let seen = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let (a, b) = (seen.clone(), seen.clone());
        let opts = usvg::Options {
            resources_dir: None,
            image_href_resolver: usvg::ImageHrefResolver {
                resolve_data: Box::new(move |mime, _, _| {
                    if let Ok(mut v) = a.lock() {
                        v.push(format!("data:{mime}"));
                    }
                    None
                }),
                resolve_string: Box::new(move |href, _| {
                    if let Ok(mut v) = b.lock() {
                        v.push(href.to_string());
                    }
                    None
                }),
            },
            fontdb: self.db.clone(),
            ..self.style()
        };
        let tree = usvg::Tree::from_data(svg, &opts).map_err(|e| format!("usvg：{e}"))?;
        let list = seen.lock().map(|v| v.clone()).unwrap_or_default();
        Ok((tree, list))
    }

    /// 倍率 1 の画素の大きさ（Kura と同じ `to_int_size`）。
    pub fn size(tree: &usvg::Tree) -> (u32, u32) {
        let s = tree.size().to_int_size();
        (s.width(), s.height())
    }

    /// 小数のままの大きさ（Chrome の `<img>` に CSS の画素で渡す）。Chrome は `<img>` を画素の格子に合わせるので、整数で
    /// ない大きさの文書は引き伸ばして描く（resvg は右端の列を半分の被覆で描く）。照合はその文書に印を付ける（ADR-60）。
    pub fn css_size(tree: &usvg::Tree) -> (f32, f32) {
        (tree.size().width(), tree.size().height())
    }

    /// 描く（倍率 `scale`。大きさは幅・高さ × 倍率の四捨五入・最小 1。sumie の `pixel_size` と同じ。ADR-78 (5)）。
    pub fn render(&self, svg: &[u8], scale: f32) -> Result<ResvgOut, String> {
        let tree = self.tree(svg)?;
        let (w, h) = if scale == 1.0 {
            Resvg::size(&tree)
        } else {
            let s = tree.size();
            ((s.width() * scale).round().max(1.0) as u32, (s.height() * scale).round().max(1.0) as u32)
        };
        let mut pixmap = tiny_skia::Pixmap::new(w.max(1), h.max(1)).ok_or("画素の領域を作れない")?;
        resvg::render(&tree, tiny_skia::Transform::from_scale(scale, scale), &mut pixmap.as_mut());
        let img = Rgba { w: pixmap.width(), h: pixmap.height(), px: pixmap.data().to_vec() };
        Ok(ResvgOut { img, fonts_used: fonts_used(&tree) })
    }
}

/// resvg が置いた字形 1 つ（m5-plan.md の単位 A：Chrome の DOM の測りと、書体と位置を比べる）。
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedGlyph {
    /// もとの字（まとまりの初めの字形にだけ入る）
    pub text: String,
    pub post_script: String,
    pub glyph: u32,
    /// 字形の原点（text の座標系）
    pub at: (f32, f32),
}

/// `text` 要素ごとの、resvg が置いた字形（群の中もたどる。文書の順）。
pub fn placed_glyphs(tree: &usvg::Tree) -> Vec<Vec<PlacedGlyph>> {
    fn walk(g: &usvg::Group, db: &fontdb::Database, out: &mut Vec<Vec<PlacedGlyph>>) {
        for n in g.children() {
            match n {
                usvg::Node::Group(c) => walk(c, db, out),
                usvg::Node::Text(t) => out.push(
                    t.layouted()
                        .iter()
                        .flat_map(|s| &s.positioned_glyphs)
                        .map(|p| {
                            let m = p.outline_transform();
                            PlacedGlyph {
                                text: p.text.clone(),
                                post_script: db.face(p.font).map(|f| f.post_script_name.clone()).unwrap_or_default(),
                                glyph: p.id.0,
                                at: (m.tx, m.ty),
                            }
                        })
                        .collect(),
                ),
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    walk(tree.root(), tree.fontdb(), &mut out);
    out
}

/// 木の文字に使われた書体（`ファミリー名（PostScript 名）`）を並べる。
pub fn fonts_used(tree: &usvg::Tree) -> Vec<String> {
    faces_used(tree).iter().map(|(family, post_script)| format!("{family}（{post_script}）")).collect()
}

/// 木の文字に使われた書体（ファミリー名と PostScript 名）を並べる。pattern・mask・clipPath・フィルタの中の木もたどる。
pub fn faces_used(tree: &usvg::Tree) -> Vec<(String, String)> {
    let db = tree.fontdb();
    let mut out = Vec::new();
    let mut stack: Vec<&usvg::Group> = vec![tree.root()];
    while let Some(g) = stack.pop() {
        if let Some(c) = g.clip_path() {
            stack.push(c.root());
        }
        if let Some(m) = g.mask() {
            stack.push(m.root());
        }
        for f in g.filters() {
            for p in f.primitives() {
                if let usvg::filter::Kind::Image(img) = p.kind() {
                    stack.push(img.root());
                }
            }
        }
        for n in g.children() {
            if let Some(paints) = paints_of(n) {
                for p in paints {
                    if let usvg::Paint::Pattern(pt) = p {
                        stack.push(pt.root());
                    }
                }
            }
            match n {
                usvg::Node::Group(c) => stack.push(c),
                usvg::Node::Text(t) => {
                    for span in t.layouted() {
                        for gl in &span.positioned_glyphs {
                            let name = db
                                .face(gl.font)
                                .map(|f| {
                                    let fam = f.families.first().map(|x| x.0.clone()).unwrap_or_default();
                                    (fam, f.post_script_name.clone())
                                })
                                .unwrap_or_else(|| ("?".into(), "?".into()));
                            if !out.contains(&name) {
                                out.push(name);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    out
}

/// 節の塗りと線の塗り（pattern の中の木をたどるため）。
fn paints_of(n: &usvg::Node) -> Option<Vec<&usvg::Paint>> {
    match n {
        usvg::Node::Path(p) => {
            Some(p.fill().map(|f| f.paint()).into_iter().chain(p.stroke().map(|s| s.paint())).collect())
        }
        _ => None,
    }
}

/// Chrome の照合の相手。
pub struct Chrome {
    pub exe: PathBuf,
    pub version: String,
}

/// 照合に使う Chrome for Testing の版。上げるときは、新しい版の絵と DOM の測りを今の版と照らしてから替える。
pub const CHROME_VERSION: &str = "159.0.8154.113";

/// 本体のリポジトリの `local/chrome/<版>/` からの道（macOS の arm64）。
const CHROME_IN_DIR: &str = "chrome-mac-arm64/Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing";

/// Chrome を起こす sh の台本。標準の入力は「道具が生きている印」で、閉じたら（道具が落ちた・止められたときも）Chrome を子ごと
/// 止める。台本は自分の組で動く（[`Chrome::command`]）ので、道具の組への信号（Ctrl-C・端末が閉じた・`timeout`）は、見張りが
/// 立つ前でも台本に届かない。止めるのは組ごと（`-$$`。前に `--` を置くと dash で効かない）。macOS では、組を止める瞬間に
/// 起こしかけの子を取りこぼすことがあるので、見張りは Chrome を起こし終えてから起こす（見張りを起こせなければ、`trap` が組を
/// 止める）。Chrome の子は取りこぼしても、親がいなくなると自分で終わる。
/// `$0` は DOM の口の管（`to`・`from`）のあるフォルダで、空なら管をつながない。`$1` からは Chrome とその引数。
const LAUNCH: &str = r#"exec 9<&0 </dev/null
trap 'kill -9 "-$$"' EXIT
if [ -n "$0" ]; then "$@" 9<&- 3<"$0/to" 4>"$0/from" & else "$@" 9<&- & fi
c=$!
{ read -r _ <&9; kill -9 "-$$"; } >/dev/null 2>&1 &
w=$!
trap - EXIT
exec 9<&-
wait "$c"; s=$?
kill -9 "$w" 2>/dev/null
exit "$s""#;

/// Chrome の 1 回の撮影の時間の上限（重い入力で止まったままにしない）。
const CHROME_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);

/// 読めなかった印の色（窓の右下の画素。切り出す領域の外）。
const LOAD_ERROR_MARK: [u8; 4] = [255, 0, 255, 255];

impl Chrome {
    pub fn find() -> Result<Chrome, String> {
        let exe = match std::env::var_os("SUMIE_CHROME") {
            Some(p) => PathBuf::from(p),
            None => chrome_home()?.join(CHROME_VERSION).join(CHROME_IN_DIR),
        };
        if !exe.exists() {
            return Err(format!("照合用の Chrome がない：{}（置き方は architecture.md §10）", exe.display()));
        }
        let mut chrome = Chrome { exe, version: String::new() };
        let mut c = chrome.command(None);
        c.arg("--version");
        let o = output(c, CHROME_TIMEOUT)?;
        if !o.status.success() {
            let why = String::from_utf8_lossy(&o.stderr);
            return Err(format!(
                "照合用の Chrome を起動できない（{}）：{}：{}",
                o.status,
                chrome.exe.display(),
                why.lines().next().unwrap_or("")
            ));
        }
        chrome.version = String::from_utf8_lossy(&o.stdout).trim().to_string();
        if chrome.version.rsplit(' ').next() != Some(CHROME_VERSION) {
            return Err(format!(
                "Chrome の版が {CHROME_VERSION} でない：{}（{}）",
                chrome.version,
                chrome.exe.display()
            ));
        }
        Ok(chrome)
    }

    /// Chrome を起こす命令（引数と出力の行き先は呼び手が足す）。起こした子の `stdin` を閉じると Chrome が止まるので、
    /// 終わるまで持っておく（`Child::wait`・`wait_with_output` は先に閉じる）。`pipes` は DOM の口の管のあるフォルダ。
    pub(crate) fn command(&self, pipes: Option<&Path>) -> Command {
        let mut c = Command::new("/bin/sh");
        c.args(["-c", LAUNCH]).arg(pipes.unwrap_or(Path::new(""))).arg(&self.exe).stdin(std::process::Stdio::piped());
        std::os::unix::process::CommandExt::process_group(&mut c, 0);
        c
    }

    /// `svg` を CSS の画素で `css_w × css_h`（小数のまま）に置いて撮り、左上の `w × h` を切り出す（`work` は使い捨ての
    /// 作業のフォルダ。並べて回すときは別々にする）。返すのは絵と、撮るのにかかった回数（撮れない・時間切れは 1 度だけ
    /// やり直す。並べて回すと、まれに Chrome が絵を書かずに終わるか止まる）。
    pub fn render(&self, svg: &Path, w: u32, h: u32, css: (f32, f32), work: &Path) -> Result<(Rgba, u32), String> {
        std::fs::create_dir_all(work).map_err(|e| e.to_string())?;
        // Chrome に渡す URL は絶対の道で作る
        let work = work.canonicalize().map_err(|e| format!("{}: {e}", work.display()))?;
        let work = work.as_path();
        let svg = svg.canonicalize().map_err(|e| format!("{}: {e}", svg.display()))?;
        let html = work.join("page.html");
        let url = file_url(&svg);
        std::fs::write(
            &html,
            format!(
                "<!doctype html><html><head><meta charset=\"utf-8\"><style>html,body{{margin:0;padding:0;\
                 background:transparent;overflow:hidden}}img{{display:block;position:absolute;left:0;top:0}}</style>\
                 </head><body><img src=\"{url}\" style=\"width:{cw}px;height:{ch}px\" \
                 onerror=\"this.style.display='none';document.documentElement.style.background='rgb(255,0,255)'\">\
                 </body></html>",
                cw = css.0,
                ch = css.1
            ),
        )
        .map_err(|e| e.to_string())?;
        // 窓は切り出す領域より 1 画素ずつ大きくして、右下の画素を読めなかった印に使う
        let (ww, wh) = (w.saturating_add(1).max(800), h.saturating_add(1).max(600));
        let (full, attempts) = self.shoot(&html, ww, wh, work)?;
        Ok((full.crop(w, h), attempts))
    }

    /// 頁を `ww × wh` の窓で撮る（`work` は絶対の道）。右下の画素が [`LOAD_ERROR_MARK`] なら、SVG を読めなかった誤り。
    pub(crate) fn shoot(&self, html: &Path, ww: u32, wh: u32, work: &Path) -> Result<(Rgba, u32), String> {
        let shot = work.join("shot.png");
        let _ = std::fs::remove_file(&shot);
        let mut attempts = 0u32;
        let mut timed_out = false;
        for attempt in 0..2 {
            attempts = attempt + 1;
            timed_out = false;
            if attempt > 0 {
                remove_work(&work.join("profile"));
            }
            let _slot = chrome_slot()?;
            let mut c = self.command(None);
            c.args([
                "--headless",
                "--disable-gpu",
                "--hide-scrollbars",
                "--no-first-run",
                "--no-default-browser-check",
                "--disable-extensions",
                "--disable-infobars",
                "--disable-background-networking",
                "--default-background-color=00000000",
                "--force-device-scale-factor=1",
                "--force-color-profile=srgb",
                "--allow-file-access-from-files",
            ])
            .arg(format!("--user-data-dir={}", work.join("profile").display()))
            .arg(format!("--window-size={ww},{wh}"))
            .arg(format!("--screenshot={}", shot.display()))
            .arg(file_url(html))
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
            let mut child = spawn(&mut c)?;
            let start = std::time::Instant::now();
            loop {
                if child.try_wait().map_err(|e| e.to_string())?.is_some() {
                    break;
                }
                if start.elapsed() > CHROME_TIMEOUT {
                    // 標準の入力を閉じると、台本が Chrome を止めて終わる
                    let _ = child.wait();
                    timed_out = true;
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            if shot.exists() {
                break;
            }
        }
        if timed_out {
            return Err(format!("Chrome が {} 秒で終わらない（{attempts} 回）", CHROME_TIMEOUT.as_secs()));
        }
        if !shot.exists() {
            return Err(format!("Chrome が撮れなかった（{attempts} 回）"));
        }
        let full = image::read_png(&shot)?;
        if full.w < ww || full.h < wh {
            return Err(format!("撮った絵が窓より小さい（{}×{}、窓 {ww}×{wh}）", full.w, full.h));
        }
        let corner = ((full.h as usize - 1) * full.w as usize + full.w as usize - 1) * 4;
        if full.px.get(corner..corner + 4) == Some(&LOAD_ERROR_MARK[..]) {
            return Err("Chrome が SVG を読めなかった（壊れた画像）".into());
        }
        Ok((full, attempts))
    }
}

/// [`Chrome::command`] の命令を起こす。1 つずつ起こす：macOS の std は管を作ったあとで「子に渡さない」印を付けるので、
/// 同時に起こすと、標準の入力の管の書き口がほかの子に渡り、閉じても Chrome がすぐに止まらない。
pub(crate) fn spawn(c: &mut Command) -> Result<std::process::Child, String> {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    c.spawn().map_err(|e| format!("Chrome を起動できない：{e}"))
}

/// 止めた Chrome の作業のフォルダを消す。台本は Chrome と一緒に止まるので、待ち終わっても Chrome がまだ書いていることがある：
/// 消えるまで少しやり直す（最長 0.5 秒ほどで終わる）。
pub(crate) fn remove_work(dir: &Path) {
    for _ in 0..100 {
        match std::fs::remove_dir_all(dir) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            _ => return,
        }
    }
}

/// [`Chrome::command`] の命令を終わりまで走らせ、出力を集める（標準の入力は終わるか `limit` まで開けておく）。
pub(crate) fn output(mut c: Command, limit: std::time::Duration) -> Result<std::process::Output, String> {
    use std::sync::mpsc::{RecvTimeoutError, channel};
    let mut child = spawn(c.stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()))?;
    let alive = child.stdin.take();
    let (done, wait) = channel::<()>();
    // 時間が過ぎたら標準の入力を閉じる：台本が Chrome を止め、下の読みが終わる
    let watch = std::thread::spawn(move || {
        let late = wait.recv_timeout(limit) == Err(RecvTimeoutError::Timeout);
        drop(alive);
        late
    });
    let o = child.wait_with_output().map_err(|e| format!("Chrome の出力を読めない：{e}"));
    drop(done);
    if watch.join().unwrap_or(false) {
        return Err(format!("Chrome が {} 秒で終わらない", limit.as_secs()));
    }
    o
}

/// 照合用の Chrome と起動の枠を置くフォルダ（本体のリポジトリの `local/chrome`。どの worktree からも同じ所）。
fn chrome_home() -> Result<PathBuf, String> {
    static HOME: std::sync::OnceLock<Result<PathBuf, String>> = std::sync::OnceLock::new();
    HOME.get_or_init(find_chrome_home).clone()
}

fn find_chrome_home() -> Result<PathBuf, String> {
    let o = Command::new("git")
        .args(["rev-parse", "--path-format=absolute", "--git-common-dir"])
        .current_dir(crate::corpus::workspace_root())
        .output()
        .map_err(|e| format!("git を起動できない：{e}"))?;
    let git = PathBuf::from(String::from_utf8_lossy(&o.stdout).trim());
    match git.parent() {
        Some(top) if o.status.success() => Ok(top.join("local/chrome")),
        _ => {
            Err("本体のリポジトリの場所が分からない（git の外では SUMIE_CHROME と SUMIE_CHROME_LOCKS の両方を渡す）"
                .into())
        }
    }
}

/// 起動の枠を待つ時間の上限。
const SLOT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30 * 60);

/// Chrome の起動の枠（機械の上のほかの仕事と合わせて 8 まで）。環境変数 `SUMIE_CHROME_LOCKS` のフォルダの
/// `chrome-<番号>.lock` を 1 つ取り、返した値を捨てるまで持つ。変数がなければ本体のリポジトリの `local/chrome/locks`。
/// 台本（共有のメモの `m4-par-tools/lib.py`）の `flock` と同じファイルを見る。
/// フォルダがないか書けなければ誤り（黙って枠なしで走らない）。枠を持ったまま道具を起こす台本は、枠を 2 つずつ取って
/// 互いに待つことがあるので、待ちが長ければ知らせ、[`SLOT_TIMEOUT`] で誤りにする。
pub(crate) fn chrome_slot() -> Result<std::fs::File, String> {
    let dir = match std::env::var_os("SUMIE_CHROME_LOCKS") {
        Some(d) if d.is_empty() => return Err("SUMIE_CHROME_LOCKS が空（別の枠の組になる）".into()),
        Some(d) => PathBuf::from(d),
        // 作るのは既定の所の `locks` だけ：書き間違えた道や、Chrome を置いていない写しのリポジトリに作ると、別の枠の組になる
        None => {
            let dir = chrome_home()?.join("locks");
            match std::fs::create_dir(&dir) {
                Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => {
                    return Err(format!(
                        "Chrome の起動の枠を作れない（SUMIE_CHROME_LOCKS で渡せる）：{}：{e}",
                        dir.display()
                    ));
                }
                _ => dir,
            }
        }
    };
    // 1 度あきらめたら、その道具の中では待ち直さない（1 枚ごとに待つと終わらない）
    static STUCK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let stuck = || format!("Chrome の起動の枠が {} 分空かない：{}", SLOT_TIMEOUT.as_secs() / 60, dir.display());
    if STUCK.load(std::sync::atomic::Ordering::Relaxed) {
        return Err(stuck());
    }
    let start = std::time::Instant::now();
    let mut told = false;
    loop {
        for i in 0..8 {
            let lock = dir.join(format!("chrome-{i}.lock"));
            let f = std::fs::File::create(&lock).map_err(|e| format!("Chrome の起動の枠：{}：{e}", lock.display()))?;
            match f.try_lock() {
                Ok(()) => return Ok(f),
                Err(std::fs::TryLockError::WouldBlock) => {}
                Err(e) => return Err(format!("Chrome の起動の枠：{}：{e}", lock.display())),
            }
        }
        if !told && start.elapsed().as_secs() >= 60 {
            told = true;
            eprintln!("Chrome の起動の枠を 60 秒待っている（枠を持ったまま道具を起こしていないか）：{}", dir.display());
        }
        if start.elapsed() > SLOT_TIMEOUT {
            STUCK.store(true, std::sync::atomic::Ordering::Relaxed);
            return Err(stuck());
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

/// ファイルの URL（空白などを % にする）。
pub(crate) fn file_url(p: &Path) -> String {
    let mut s = String::from("file://");
    for b in p.to_string_lossy().bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) {
            s.push(b as char);
        } else {
            s.push_str(&format!("%{b:02X}"));
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launched_program_ends_with_the_tool() {
        // Chrome の代わりに sh を起こす（Chrome のない機械でも通る）
        let sh = Chrome { exe: PathBuf::from("/bin/sh"), version: String::new() };
        let mut c = sh.command(None);
        c.args(["-c", "cat; echo \"$1 $2\"; exit 3", "x", "a b", "$0"]);
        let o = output(c, CHROME_TIMEOUT).unwrap();
        assert_eq!((o.stdout.as_slice(), o.status.code()), (&b"a b $0\n"[..], Some(3)));
        // 時間の上限を過ぎたら止める
        let mut c = sh.command(None);
        c.args(["-c", "sleep 60"]);
        let start = std::time::Instant::now();
        assert!(output(c, std::time::Duration::from_millis(100)).is_err());
        assert!(start.elapsed().as_secs() < 50, "時間の上限で止まらない");
        // 標準の入力を閉じると（道具が落ちたときも同じ）、起こしたものが、その子も止まる
        let mut c = sh.command(None);
        c.args(["-c", "ps -o pgid= -p $$; sleep 60 & echo $!; echo $$; wait"]).stdout(std::process::Stdio::piped());
        let start = std::time::Instant::now();
        let mut child = spawn(&mut c).unwrap();
        let mut from = std::io::BufRead::lines(std::io::BufReader::new(child.stdout.take().unwrap()));
        let mut number = || from.next().unwrap().unwrap().trim().parse::<u32>().unwrap();
        // 道具とは別の組で動く：道具の組への信号が、見張りの立つ前の台本に届かない
        assert_eq!(number(), child.id());
        let pids = [number(), number()].map(|p| p.to_string());
        child.wait().unwrap();
        // 止まった孫を片づけるのは init なので、少し待つ
        let gone = |p: &String| {
            let alive = Command::new("/bin/sh").args(["-c", "kill -0 \"$0\" 2>/dev/null", p]).status().unwrap();
            !alive.success()
        };
        while !pids.iter().all(gone) {
            assert!(start.elapsed().as_secs() < 50, "起こしたものが残っている：{pids:?}");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(start.elapsed().as_secs() < 50, "自分で終わるまで止まらない");
    }

    #[test]
    fn font_files_are_sorted_by_path_and_skip_links_and_other_files() {
        let dir = std::env::temp_dir().join(format!("sumie-fonts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        for n in ["b.ttf", "A.TTC", "a.otf", "c.txt", "sub/d.ttf"] {
            std::fs::write(dir.join(n), b"x").unwrap();
        }
        std::os::unix::fs::symlink(dir.join("b.ttf"), dir.join("link.ttf")).unwrap();
        let got: Vec<String> = font_files(std::slice::from_ref(&dir))
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().to_string())
            .collect();
        // 道の文字列の順（大文字が先）・入れ子とシンボリックリンクと別の拡張子は飛ばす
        assert_eq!(got, ["A.TTC", "a.otf", "b.ttf"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn m0_sizes_and_images_are_not_read() {
        let resvg = Resvg::new(&Fonts::None);
        let dir = crate::corpus::workspace_root().join("tests/svg/m0");
        let mut got = Vec::new();
        for n in ["no-size.svg", "rect.svg", "stroke-circle.svg", "viewbox-only.svg"] {
            let t = resvg.tree(&std::fs::read(dir.join(n)).unwrap()).unwrap();
            got.push((n, Resvg::size(&t)));
        }
        // 大きさのない文書は中身の外接矩形（ADR-58 (1)）
        assert_eq!(
            got,
            [
                ("no-size.svg", (50, 50)),
                ("rect.svg", (64, 48)),
                ("stroke-circle.svg", (64, 64)),
                ("viewbox-only.svg", (30, 20))
            ]
        );
        // Kura の設定は画像の参照を読まない（data: の PNG も描かない）
        let png = {
            let p = std::env::temp_dir().join(format!("sumie-1px-{}.png", std::process::id()));
            crate::image::write_png(&p, &Rgba { w: 1, h: 1, px: vec![255, 0, 0, 255] }).unwrap();
            let b = std::fs::read(&p).unwrap();
            let _ = std::fs::remove_file(&p);
            b
        };
        let svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"4\" height=\"4\"><image width=\"4\" height=\"4\" href=\"data:image/png;base64,{}\"/></svg>",
            base64(&png)
        );
        let out = resvg.render(svg.as_bytes(), 1.0).unwrap();
        assert!(out.img.px.iter().all(|&b| b == 0), "画像を描いた");
        assert_eq!(file_url(Path::new("/a b/é.svg")), "file:///a%20b/%C3%A9.svg");
    }

    fn base64(b: &[u8]) -> String {
        const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut s = String::new();
        for c in b.chunks(3) {
            let n = (u32::from(c[0]) << 16)
                | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
                | u32::from(*c.get(2).unwrap_or(&0));
            for k in 0..4 {
                if k <= c.len() {
                    s.push(T[((n >> (18 - 6 * k)) & 63) as usize] as char);
                } else {
                    s.push('=');
                }
            }
        }
        s
    }

    /// Kura の設定の resvg（raster-images なし）は、絵文字に Apple Color Emoji を選び、何も描かない（送りの幅だけ空く。
    /// ADR-56 (2) を決めた確かめ）。システムのフォントのある macOS で手で回す：`cargo test -p sumie-tools -- --ignored emoji`
    #[test]
    #[ignore]
    fn emoji_is_not_drawn_by_resvg() {
        let resvg = Resvg::new(&Fonts::System);
        let svg = std::fs::read(crate::corpus::workspace_root().join("tests/svg/m0/emoji.svg")).unwrap();
        let out = resvg.render(&svg, 1.0).unwrap();
        assert!(out.fonts_used.iter().any(|f| f.starts_with("Apple Color Emoji")), "{:?}", out.fonts_used);
        // 「A」の右（x ≥ 24）は透明のまま
        let (w, h) = (out.img.w as usize, out.img.h as usize);
        let drawn = (0..h).flat_map(|y| (24..w).map(move |x| (y * w + x) * 4 + 3)).any(|i| out.img.px[i] != 0);
        assert!(!drawn, "絵文字の所に何か描いた");
        // 「A」は描く
        assert!(out.img.px.chunks(4).any(|p| p[3] != 0));
    }

    /// Chrome が読めない SVG を誤りにする（Chrome のある macOS で手で回す：`cargo test -p sumie-tools -- --ignored chrome`）。
    #[test]
    #[ignore]
    fn chrome_marks_unreadable_svg() {
        let chrome = Chrome::find().unwrap();
        let dir = std::env::temp_dir().join(format!("sumie-chrome-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let bad = dir.join("bad.svg");
        std::fs::write(&bad, b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"40\" height=\"40\"><rect").unwrap();
        let e = chrome.render(&bad, 40, 40, (40.0, 40.0), &dir.join("w1")).unwrap_err();
        assert!(e.contains("読めなかった"), "{e}");
        let good = dir.join("good.svg");
        std::fs::write(&good, b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"40\" height=\"40\"><rect width=\"40\" height=\"40\" fill=\"#f0f\"/></svg>").unwrap();
        // 全面が印の色でも、切り出す領域の外の画素は透明なので誤りにしない
        let (img, _) = chrome.render(&good, 40, 40, (40.0, 40.0), &dir.join("w2")).unwrap();
        assert_eq!(&img.px[0..4], &[255, 0, 255, 255]);
        // 小数の大きさも撮れる（Chrome は <img> を画素の格子に合わせて引き伸ばすので、値は照合で印を付けて見る）
        let half = dir.join("half.svg");
        std::fs::write(&half, b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10.5\" height=\"4\"><rect width=\"10.5\" height=\"4\"/></svg>").unwrap();
        let (img, _) = chrome.render(&half, 11, 4, (10.5, 4.0), &dir.join("w3")).unwrap();
        assert_eq!((img.w, img.h), (11, 4));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
