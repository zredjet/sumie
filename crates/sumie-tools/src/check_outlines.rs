//! `check-outlines`：字形の輪郭の照らし（M5 の単位 G）。書体の全字形を sumie と skrifa の両方で読み、輪郭を書体の単位で比べる。
//!
//! `check-outlines [--fonts system|<dir>] [--list <道の一覧>] [--filter <ファイル名の一部>] [--jobs N] [--out <file>]`
//!
//! - skrifa（resvg の下の依存と同じ版）は、出力だけを使い、コードは読まない。可変の書体は既定の位置で比べる。
//! - 輪郭の順・始めの点・向き・点の座標が全部同じことを見る。受ける違いは次の 2 つだけで、ほかの違い・壊れた字形・上限に当たる字形・
//!   読めない書体が 1 つでもあれば終わりの状態は 1。
//!   - 複合の字形の横のずれ。左の余白を、sumie は部品ごとに、skrifa は全体で合わせる（ADR-229 (3)。CoreText に合わせて決めた）。量が
//!     この差とちょうど合うときだけ受ける（[`Slides`]）。
//!   - CFF の座標の小数。skrifa は書体の単位の整数に切り捨てる。こちらも切り捨てれば同じになるときだけ受ける。だから、CFF の座標の
//!     1 単位に満たない間違いは、この照らしでは見つからない（数に出るだけ。整数だけの書体なら 0 のはず）。
//! - 点が 1 つだけの輪郭は、skrifa の側で捨てる（ADR-229 (5)）。輪郭の向きの違い（ADR-229 (10)）は CoreText との間だけのもので、
//!   ここには出ない。
//!
//! システムの書体から作った結果は手元（`local/`）だけに置き、リポジトリに入れない。

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use skrifa::MetadataProvider as _;
use skrifa::instance::{LocationRef, Size};
use skrifa::outline::{DrawSettings, OutlineGlyphFormat, OutlinePen};
use skrifa::raw::TableProvider as _;
use skrifa::raw::tables::glyf::{CompositeGlyphFlags, Glyf, Glyph};
use skrifa::raw::tables::hmtx::Hmtx;
use skrifa::raw::tables::loca::Loca;
use skrifa::{FontRef, GlyphId, Tag};
use sumie::fuzzing::{Check, GlyphState, font_outlines};
use sumie::{FontKey, FontLimits, FontSet, FontSource};
use sumie_testkit::jsonl::Line;

use crate::inject::face_count;
use crate::oracle::{SYSTEM_FONT_DIRS, font_files};

/// 同じとみなす差（書体の単位）。skrifa は glyf の座標を 26.6 の画素に丸めるので、拡大して描かせてもこれだけは残る。
const NEAR: f64 = 0.0035;

type Point = [f64; 2];

/// 線か曲線 1 本（始めの点を含む。点の数が 2 なら線・3 なら 2 次・4 なら 3 次）。
type Segment = Vec<Point>;

/// 輪郭 1 つ。
type Contour = Vec<Segment>;

/// 照らしの答え。並びは要約に出す順。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    /// 同じ（閉じる線を書くかどうかと、1 点につぶれた線と曲線は、[`Builder`] がそろえるので見ない）
    Same,
    /// 複合の字形の輪郭が、左の余白の扱いの差だけ横にずれる（ADR-229 (3)）
    Shifted,
    /// CFF の座標の小数を切り捨てれば同じ：skrifa は小数を落とす
    Fraction,
    /// どちらも読めない
    BothBroken,
    Different,
    /// sumie だけが壊れているとした
    Broken,
    /// sumie の字形ごとの上限に当たった
    TooComplex,
    /// skrifa だけが読めない
    OnlySumie,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Same => "同じ",
            Kind::Shifted => "横のずれ（左の余白の扱い）",
            Kind::Fraction => "CFF の小数（skrifa は切り捨てる）",
            Kind::BothBroken => "どちらも読めない",
            Kind::Different => "違う",
            Kind::Broken => "sumie だけが読めない",
            Kind::TooComplex => "字形ごとの上限に当たる",
            Kind::OnlySumie => "skrifa だけが読めない",
        }
    }

    /// 理由の分かっている違いか。
    fn explained(self) -> bool {
        matches!(self, Kind::Same | Kind::Shifted | Kind::Fraction)
    }
}

/// sumie の読みの答えと、skrifa が読めたかから。どちらも読めたときだけ輪郭を比べる。
fn judge(ours: GlyphState, theirs: bool, compare: impl FnOnce() -> Kind) -> Kind {
    match (ours, theirs) {
        (GlyphState::TooComplex, _) => Kind::TooComplex,
        (GlyphState::Broken, true) => Kind::Broken,
        (GlyphState::Broken, false) => Kind::BothBroken,
        (GlyphState::Read, false) => Kind::OnlySumie,
        (GlyphState::Read, true) => compare(),
    }
}

/// 輪郭を組み立てる。閉じる線を足し、1 点につぶれた線と曲線を捨てて、書き方をそろえる。
#[derive(Default)]
struct Builder {
    contours: Vec<Contour>,
    open: Contour,
    start: Point,
    at: Point,
    /// 受けた座標を割る数
    scale: f64,
}

fn close_to(a: Point, b: Point) -> bool {
    (a[0] - b[0]).abs() <= NEAR && (a[1] - b[1]).abs() <= NEAR
}

impl Builder {
    fn new(scale: f64) -> Builder {
        Builder { scale, ..Builder::default() }
    }

    fn start(&mut self, p: Point) {
        self.end();
        self.start = p.map(|v| v / self.scale);
        self.at = self.start;
    }

    fn segment(&mut self, rest: &[Point]) {
        let mut s = vec![self.at];
        s.extend(rest.iter().map(|p| p.map(|v| v / self.scale)));
        self.at = s[s.len() - 1];
        if s.iter().any(|p| !close_to(*p, s[0])) {
            self.open.push(s);
        }
    }

    fn end(&mut self) {
        if !close_to(self.at, self.start) {
            self.open.push(vec![self.at, self.start]);
        }
        self.at = self.start;
        if !self.open.is_empty() {
            self.contours.push(std::mem::take(&mut self.open));
        }
    }

    fn finish(mut self) -> Vec<Contour> {
        self.end();
        self.contours
    }
}

impl OutlinePen for Builder {
    fn move_to(&mut self, x: f32, y: f32) {
        self.start([x.into(), y.into()]);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.segment(&[[x.into(), y.into()]]);
    }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        self.segment(&[[cx.into(), cy.into()], [x.into(), y.into()]]);
    }
    fn curve_to(&mut self, ax: f32, ay: f32, bx: f32, by: f32, x: f32, y: f32) {
        self.segment(&[[ax.into(), ay.into()], [bx.into(), by.into()], [x.into(), y.into()]]);
    }
    fn close(&mut self) {
        self.end();
    }
}

/// sumie の命令と座標（1 em の座標）から。`upem` は 1 em の単位の数。`whole` なら、書体の単位の小数を切り捨てる。
fn from_sumie(verbs: &[u8], coords: &[f64], upem: f64, whole: bool) -> Vec<Contour> {
    let mut b = Builder::new(1.0);
    // skrifa は、整数のすぐ下の数（9.999985 など）を整数とみてから切り捨てる。境は、本物の書体の出力で 0.99904 と 0.99995 の間
    let unit = |v: f64| if whole { (v * upem + 1.0 / 2048.0).floor() } else { v * upem };
    let mut points = coords.as_chunks::<2>().0.iter().map(|p| p.map(unit));
    for v in verbs {
        match v {
            0 => b.start(points.next().unwrap_or_default()),
            1..=3 => {
                let rest: Vec<Point> = points.by_ref().take(usize::from(*v)).collect();
                b.segment(&rest);
            }
            _ => b.end(),
        }
    }
    b.finish()
}

/// 輪郭が、横に `dx` ずれているほかは同じか。
fn same_contour(a: &Contour, b: &Contour, dx: f64) -> bool {
    let same =
        |p: &Segment, q: &Segment| p.len() == q.len() && p.iter().zip(q).all(|(p, q)| close_to([p[0] - dx, p[1]], *q));
    a.len() == b.len() && a.iter().zip(b).all(|(p, q)| same(p, q))
}

/// どちらも読めた字形の輪郭を比べる。`slides` は、あってよい横のずれの量（sumie − skrifa）。
fn compare(a: &[Contour], b: &[Contour], slides: &[f64]) -> Kind {
    let same = |slides: &[f64]| {
        a.len() == b.len() && a.iter().zip(b).all(|(a, b)| slides.iter().any(|dx| same_contour(a, b, *dx)))
    };
    if same(&[0.0]) {
        Kind::Same
    } else if same(slides) {
        Kind::Shifted
    } else {
        Kind::Different
    }
}

/// 複合の字形の、あってよい横のずれを出すもの。
struct Slides<'a> {
    loca: Loca<'a>,
    glyf: Glyf<'a>,
    hmtx: Hmtx<'a>,
}

impl<'a> Slides<'a> {
    fn open(font: &FontRef<'a>) -> Option<Slides<'a>> {
        Some(Slides { loca: font.loca(None).ok()?, glyf: font.glyf().ok()?, hmtx: font.hmtx().ok()? })
    }

    /// 字形と、その左の余白 − xMin。
    fn glyph(&self, g: GlyphId) -> Option<(Glyph<'a>, f64)> {
        let glyph = self.loca.get_glyf(g, &self.glyf).ok()??;
        let bearing = self.hmtx.side_bearing(g)?;
        let gap = f64::from(bearing) - f64::from(glyph.x_min());
        Some((glyph, gap))
    }

    /// 部品の余白の合わせ（sumie。部品の横の倍率を掛ける）− 全体の余白の合わせ（skrifa。USE_MY_METRICS の部品があればその余白）。
    /// どの輪郭がどの部品のものかは見ないので、部品ごとの量のどれかに合えばよい。複合の字形でなければ空。
    fn of(&self, g: GlyphId) -> Vec<f64> {
        let Some((Glyph::Composite(whole), gap)) = self.glyph(g) else { return Vec::new() };
        let (mut parts, mut wholes) = (Vec::new(), vec![gap]);
        let mut left = vec![(whole, 1.0)];
        // 部品の数は sumie の上限（1,024）まで。輪になった部品もここで止まる
        for _ in 0..=1024 {
            let Some((composite, scale)) = left.pop() else { break };
            for c in composite.components() {
                let Some((glyph, gap)) = self.glyph(c.glyph.into()) else { continue };
                if c.flags.contains(CompositeGlyphFlags::USE_MY_METRICS) {
                    wholes.push(gap);
                }
                let scale = scale * f64::from(c.transform.xx.to_f32());
                match glyph {
                    Glyph::Simple(_) => parts.push(gap * scale),
                    Glyph::Composite(inner) => left.push((inner, scale)),
                }
            }
        }
        parts.iter().flat_map(|p| wholes.iter().map(move |w| p - w)).collect()
    }
}

/// ファイル 1 つの結果。
#[derive(Debug, Default)]
struct Tally {
    faces: usize,
    glyphs: usize,
    /// 1 つの字形の手間の最大と、その字形
    most: (u64, String),
    kinds: BTreeMap<Kind, usize>,
    /// 種類ごとの初めのいくつか（要約に出す）
    samples: BTreeMap<Kind, Vec<String>>,
    /// 同じでない字形（JSON の行）
    lines: Vec<String>,
    /// 輪郭の表が前の書体と同じなので飛ばした書体
    repeated: usize,
    /// 輪郭の表がないか、sumie が読まない表（CFF2）だけの書体
    without: Vec<String>,
    errors: Vec<String>,
}

impl Tally {
    fn add(&mut self, face: &str, glyph: u16, char: Option<char>, kind: Kind) {
        *self.kinds.entry(kind).or_default() += 1;
        if kind == Kind::Same {
            return;
        }
        let samples = self.samples.entry(kind).or_default();
        if samples.len() < 3 {
            samples.push(format!("{face}:{glyph}"));
        }
        let line = Line::new().str("face", face).int("glyph", glyph).str("kind", kind.name());
        let line = match char {
            Some(c) => line.str("char", format!("U+{:04X}", u32::from(c))),
            None => line,
        };
        self.lines.push(line.to_json());
    }

    /// あとのファイルの結果を足す。
    fn join(&mut self, other: Tally) {
        self.faces += other.faces;
        self.glyphs += other.glyphs;
        self.repeated += other.repeated;
        if other.most.0 > self.most.0 {
            self.most = other.most;
        }
        for (k, n) in other.kinds {
            *self.kinds.entry(k).or_default() += n;
        }
        for (k, s) in other.samples {
            let all = self.samples.entry(k).or_default();
            all.extend(s);
            all.truncate(8);
        }
        self.lines.extend(other.lines);
        self.without.extend(other.without);
        self.errors.extend(other.errors);
    }

    /// 合否。
    fn verdict(&self) -> Result<(), String> {
        if self.glyphs == 0 {
            return Err("読んだ字形が 1 つもない（--fonts・--list・--filter を確かめる）".into());
        }
        let unexplained: usize = self.kinds.iter().filter(|(k, _)| !k.explained()).map(|(_, n)| n).sum();
        match (unexplained, self.errors.len()) {
            (0, 0) => Ok(()),
            (n, e) => Err(format!("理由の分からない違い {n}・誤り {e}")),
        }
    }
}

/// ファイル 1 つの、書体ごとの全字形を照らす。
fn check_file(path: &Path) -> Tally {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    match std::fs::read(path) {
        Ok(data) => check_bytes(&name, data),
        Err(e) => Tally { errors: vec![format!("{name}：{e}")], ..Tally::default() },
    }
}

/// 輪郭の表が前の書体と同じ書体は飛ばす。
fn check_bytes(name: &str, data: Vec<u8>) -> Tally {
    let mut t = Tally::default();
    let data = Arc::new(data);
    let source = FontSource { key: FontKey([0; 32]), data: data.clone() };
    let mut seen = BTreeSet::new();
    let faces = face_count(&data);
    if faces == 0 {
        t.errors.push(format!("{name}：書体が 1 つもない"));
    }
    for index in 0..faces {
        let face = format!("{name}#{index}");
        let font = match FontRef::from_index(&data, index) {
            Ok(f) => f,
            Err(e) => {
                // 書体の数が壊れた TTC で回り続けないように、ここでやめる
                t.errors.push(format!("{face}：skrifa が書体を読めない（{e}）"));
                break;
            }
        };
        let tables = [b"glyf", b"loca", b"CFF ", b"CFF2", b"hmtx", b"hhea", b"head", b"maxp"]
            .map(|tag| font.table_data(Tag::new(tag)).map(|d| (d.as_bytes().as_ptr() as usize, d.len())));
        if seen.insert(tables) {
            check_face(&mut t, &face, &source, index, &font);
        } else {
            t.repeated += 1;
        }
    }
    t
}

fn check_face(t: &mut Tally, face: &str, source: &FontSource, index: u32, font: &FontRef<'_>) {
    // どちらかがない書体（絵だけの書体など）は、sumie が書体として受けない
    let (upem, glyphs) =
        font.head().ok().zip(font.maxp().ok()).map_or((1.0, 0), |(h, m)| (f64::from(h.units_per_em()), m.num_glyphs()));
    let outlines = font.outline_glyphs();
    let format = outlines.format();
    // glyf は 26.6 の画素に丸めるので拡大して描かせる。CFF は書体の単位の整数に切り捨て、32,768 画素であふれるので、そのまま
    let zoom = if format == Some(OutlineGlyphFormat::Glyf) { 16.0 } else { 1.0 };
    let size = Size::new((upem * zoom) as f32);
    let cff = format == Some(OutlineGlyphFormat::Cff);
    let slides = if cff { None } else { Slides::open(font) };
    let chars: BTreeMap<u32, char> =
        font.charmap().mappings().filter_map(|(c, g)| Some((g.to_u32(), char::from_u32(c)?))).collect();
    let read = font_outlines(source, Some(index), 0..u32::from(glyphs), &sumie::Never, &mut |g| {
        let id = GlyphId::from(g.glyph);
        let mut pen = Builder::new(zoom);
        let theirs = outlines
            .get(id)
            .is_some_and(|o| o.draw(DrawSettings::unhinted(size, LocationRef::default()), &mut pen).is_ok());
        let kind = judge(g.state, theirs, || {
            let theirs = pen.finish();
            let ours = |whole| from_sumie(g.verbs, g.coords, upem, whole);
            let slides = slides.as_ref().map_or(Vec::new(), |s| s.of(id));
            match compare(&ours(false), &theirs, &slides) {
                Kind::Different if cff && compare(&ours(true), &theirs, &[]) == Kind::Same => Kind::Fraction,
                kind => kind,
            }
        });
        t.add(face, g.glyph, chars.get(&g.glyph.into()).copied(), kind);
        if g.work > t.most.0 {
            t.most = (g.work, format!("{face}:{}", g.glyph));
        }
    });
    if read.check != Check::Ok {
        t.errors.push(format!("{face}：{:?}", read.check));
    }
    t.glyphs += read.glyphs;
    if read.faces > 0 {
        t.faces += 1;
        if read.glyphs == 0 || read.glyphs != usize::from(glyphs) {
            t.errors.push(format!("{face}：{glyphs} 字形のうち {} だけを読んだ", read.glyphs));
        }
        return;
    }
    // CFF2 は v1 の外（ADR-229 (2)）
    match format {
        None => t.without.push(face.into()),
        Some(OutlineGlyphFormat::Cff2) => t.without.push(format!("{face}（CFF2）")),
        Some(f) => {
            // 書体の索引（単位 F）が飛ばした書体は、輪郭まで来ない
            let set = FontSet::new(std::slice::from_ref(source), &FontLimits::DEFAULT, &sumie::Never);
            let skipped = set
                .ok()
                .and_then(|s| s.report().skipped().find(|s| s.index.is_none_or(|i| i == index)).map(|s| s.reason));
            t.errors.push(format!("{face}：skrifa は輪郭の表（{f:?}）を読めるが、sumie は読まない（{skipped:?}）"));
        }
    }
}

/// ファイルを並べて照らし、道の順に足す。
fn check_files(files: &[PathBuf], jobs: usize) -> Tally {
    let (next, results) = (AtomicUsize::new(0), Mutex::new(Vec::new()));
    std::thread::scope(|s| {
        for _ in 0..jobs {
            s.spawn(|| {
                while let Some((k, file)) =
                    Some(next.fetch_add(1, Ordering::Relaxed)).and_then(|k| Some((k, files.get(k)?)))
                {
                    let t = check_file(file);
                    results.lock().unwrap_or_else(|e| e.into_inner()).push((k, t));
                }
            });
        }
    });
    let mut results = results.into_inner().unwrap_or_else(|e| e.into_inner());
    results.sort_by_key(|(k, _)| *k);
    let mut all = Tally::default();
    for (_, t) in results {
        all.join(t);
    }
    all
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
    let t = check_files(&files, num_arg::<usize>(args, "--jobs", 4)?.max(1));

    for e in &t.errors {
        println!("誤り：{e}");
    }
    if !t.without.is_empty() {
        println!("輪郭の表を読まない書体 {}：{}", t.without.len(), t.without.join("・"));
    }
    println!(
        "ファイル {}・書体 {}（ほかに、輪郭の表が前の書体と同じ {}）・字形 {}・1 字形の手間の最大 {}（{}）",
        files.len(),
        t.faces,
        t.repeated,
        t.glyphs,
        t.most.0,
        t.most.1
    );
    for (kind, n) in &t.kinds {
        let samples = t.samples.get(kind).map_or(String::new(), |s| format!("：{}", s.join("・")));
        println!("{n:>9} {}{samples}", kind.name());
    }
    if let Some(out) = arg(args, "--out") {
        let mut text = t.lines.join("\n");
        if !text.is_empty() {
            text.push('\n');
        }
        std::fs::write(out, text).map_err(|e| format!("{out}：{e}"))?;
    }
    t.verdict()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 線だけの輪郭（終わりは閉じる）。
    fn polygon(points: &[Point]) -> Contour {
        let mut b = Builder::new(1.0);
        b.start(points[0]);
        for p in &points[1..] {
            b.segment(&[*p]);
        }
        b.finish().remove(0)
    }

    fn moved(c: &Contour, dx: f64, dy: f64) -> Contour {
        c.iter().map(|s| s.iter().map(|p| [p[0] + dx, p[1] + dy]).collect()).collect()
    }

    const SQUARE: [Point; 4] = [[0.0, 0.0], [100.0, 0.0], [100.0, 100.0], [0.0, 100.0]];

    #[test]
    fn sumie_outlines_are_scaled_to_font_units() {
        // 三角と、2 次・3 次の曲線を 1 つずつ持つ輪郭と、点が 1 つの輪郭。閉じる線は足し、1 点につぶれた線と曲線は捨てる
        let verbs = [0, 1, 1, 1, 5, 0, 2, 2, 3, 5, 0, 2, 5];
        let coords = [
            0.0, 0.0, 0.5, 0.0, 0.5, 0.0, 0.0, 0.5, // 三角
            0.0, 0.0, 0.1, 0.1, 0.2, 0.0, 0.2, 0.0, 0.2, 0.0, 0.3, 0.1, 0.4, 0.1, 0.0, 0.0, // 曲線
            0.7, 0.7, 0.7, 0.7, 0.7, 0.7,
        ];
        let got = from_sumie(&verbs, &coords, 1000.0, false);
        assert_eq!(got.len(), 2);
        assert!(same_contour(&got[0], &polygon(&[[0.0, 0.0], [500.0, 0.0], [0.0, 500.0]]), 0.0));
        assert_eq!(got[1].iter().map(Vec::len).collect::<Vec<_>>(), [3, 4]);
        assert!(close_to(got[1][1][0], [200.0, 0.0]) && close_to(got[1][1][3], [0.0, 0.0]));
    }

    #[test]
    fn differences_are_named() {
        let a = polygon(&SQUARE);
        let mut turned = SQUARE;
        turned.rotate_left(1);
        let turned = polygon(&turned);
        let line = polygon(&[[5.0, 5.0], [9.0, 9.0]]);
        for slides in [&[][..], &[-7.0, 2.0]] {
            let kind = |b: &[Contour]| compare(std::slice::from_ref(&a), b, slides);
            let one = |b: Contour| kind(&[b]);
            assert_eq!(one(a.clone()), Kind::Same);
            // 始めの点の違いと、面積のない輪郭の過不足も、違い
            assert_eq!(one(turned.clone()), Kind::Different);
            assert_eq!(kind(&[line.clone(), a.clone()]), Kind::Different);
            // 横のずれは、決まった量だけを受ける
            assert_eq!(one(moved(&a, 7.0, 0.0)), if slides.is_empty() { Kind::Different } else { Kind::Shifted });
            assert_eq!(one(moved(&a, -7.0, 0.0)), Kind::Different);
            assert_eq!(one(moved(&a, 7.0, 7.0)), Kind::Different);
            assert_eq!(one(moved(&a, 0.0, 0.01)), Kind::Different);
            // 向き・輪郭の数・点の数の違い
            assert_eq!(one(polygon(&SQUARE.map(|[x, y]| [y, x]))), Kind::Different);
            assert_eq!(kind(&[a.clone(), a.clone()]), Kind::Different);
            assert_eq!(one(polygon(&SQUARE[..3])), Kind::Different);
            assert_eq!(kind(&[]), Kind::Different);
        }
        // 輪郭ごとに違う量のずれ
        let two = [a.clone(), moved(&a, 200.0, 0.0)];
        let slid = [moved(&a, -2.0, 0.0), moved(&a, 207.0, 0.0)];
        assert_eq!(compare(&two, &slid, &[-7.0, 2.0]), Kind::Shifted);
        assert_eq!(compare(&two, &slid, &[-7.0]), Kind::Different);
    }

    #[test]
    fn fractions_are_cut_toward_minus_infinity() {
        // 切り捨てると、終わりの点が始めの点に重なって、閉じる線がなくなる
        let verbs = [0, 1, 1, 1, 5];
        let coords = [0.0101, 0.0, 0.099_999_98, 0.0009, 0.1, -0.0001, 0.010_999, 0.0002];
        let got = from_sumie(&verbs, &coords, 1000.0, true);
        assert_eq!(got, [polygon(&[[10.0, 0.0], [100.0, 0.0], [100.0, -1.0]])]);
        assert_eq!(from_sumie(&verbs, &coords, 1000.0, false)[0].len(), 4);
    }

    #[test]
    fn a_curve_is_not_a_line() {
        // 端が同じでも、線と曲線・2 次と 3 次は違う
        let shape = |rest: &[Point]| {
            let mut b = Builder::new(1.0);
            b.start([0.0, 0.0]);
            b.segment(rest);
            b.segment(&[[50.0, 90.0]]);
            b.finish()
        };
        let line = shape(&[[100.0, 0.0]]);
        let quad = shape(&[[50.0, 0.0], [100.0, 0.0]]);
        let cubic = shape(&[[50.0, 0.0], [50.0, 0.0], [100.0, 0.0]]);
        assert_eq!(compare(&line, &quad, &[]), Kind::Different);
        assert_eq!(compare(&quad, &cubic, &[]), Kind::Different);
    }

    #[test]
    fn states_and_errors_decide_the_verdict() {
        use GlyphState::{Broken, Read, TooComplex};
        let kind = |ours, theirs| judge(ours, theirs, || Kind::Same);
        assert_eq!(kind(Read, true), Kind::Same);
        assert_eq!(kind(Read, false), Kind::OnlySumie);
        assert_eq!([kind(Broken, true), kind(Broken, false)], [Kind::Broken, Kind::BothBroken]);
        assert_eq!([kind(TooComplex, true), kind(TooComplex, false)], [Kind::TooComplex; 2]);

        let tally = |kind, errors: &[&str]| {
            let mut t = Tally { glyphs: 1, ..Tally::default() };
            t.add("a#0", 3, Some('A'), kind);
            t.errors.extend(errors.iter().map(ToString::to_string));
            t
        };
        for kind in [Kind::Same, Kind::Shifted, Kind::Fraction] {
            assert_eq!(tally(kind, &[]).verdict(), Ok(()));
            assert!(tally(kind, &["読めない"]).verdict().is_err());
        }
        for kind in [Kind::BothBroken, Kind::Different, Kind::Broken, Kind::TooComplex, Kind::OnlySumie] {
            assert!(tally(kind, &[]).verdict().is_err(), "{kind:?}");
        }
        assert!(Tally::default().verdict().is_err());
        assert_eq!(tally(Kind::Same, &[]).lines, Vec::<String>::new());
        assert_eq!(tally(Kind::Different, &[]).lines, [r#"{"face":"a#0","glyph":3,"kind":"違う","char":"U+0041"}"#]);
    }

    #[test]
    fn every_face_of_a_file_is_counted() {
        use sumie_testkit::font_gen::{FontBuilder, collection};
        let font = |upem| FontBuilder::new(upem, &[(500, 0)]).with_empty_outlines();
        // 2 つ目からの書体も読む
        let t = check_bytes("two.ttc", collection(&[font(1000), font(2048)]));
        assert_eq!((t.errors.clone(), t.faces, t.repeated, t.glyphs), (Vec::new(), 2, 0, 2));
        assert_eq!((t.verdict(), t.lines), (Ok(()), Vec::new()));
        // 長さがファイルの外まで伸びた表は、skrifa だけが読めない（黙って飛ばさない）
        let mut long = font(1000).build();
        let at = long.windows(4).position(|w| w == b"glyf").expect("表の一覧にある");
        long[at + 12..at + 16].copy_from_slice(&0x00ff_ffffu32.to_be_bytes());
        assert!(check_bytes("long.ttf", long).verdict().is_err());
        // 輪郭の表のない書体は、読まない書体に数える
        let t = check_bytes("none.ttf", font(1000).without(b"glyf").without(b"loca").build());
        assert_eq!((t.errors.clone(), t.faces, t.without.clone()), (Vec::new(), 0, vec!["none.ttf#0".into()]));
        assert!(t.verdict().is_err());
        // 書体が 1 つもない TTC・切れた TTC・フォントでないもの
        let mut empty = collection(&[font(1000)]);
        empty[8..12].fill(0);
        let mut many = collection(&[font(1000)]);
        many[8..12].fill(0xff);
        for bytes in [empty, many, b"not a font".to_vec()] {
            assert_eq!(check_bytes("odd", bytes).errors.len(), 1);
        }
    }

    /// リポジトリの試験の書体（18 書体）の全字形。違いは、左の余白の扱いだけ（ADR-229 (3)）。
    #[test]
    fn the_test_fonts_agree() {
        let dir = crate::corpus::workspace_root().join("tests/fonts/resvg");
        let t = check_files(&font_files(&[dir]), 4);
        assert_eq!(t.errors, Vec::<String>::new());
        assert_eq!(t.without, Vec::<String>::new());
        assert_eq!((t.faces, t.glyphs), (18, 44_660));
        let kinds: Vec<(Kind, usize)> = t.kinds.into_iter().collect();
        assert_eq!(kinds, [(Kind::Same, 44_627), (Kind::Shifted, 33)]);
    }
}
