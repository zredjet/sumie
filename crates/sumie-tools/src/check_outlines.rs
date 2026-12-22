//! `check-outlines`：字形の輪郭の照らし（M5 の単位 G）。書体の全字形を sumie と skrifa の両方で読み、輪郭を書体の単位で比べる。
//!
//! `check-outlines [--fonts system|<dir>] [--list <道の一覧>] [--filter <ファイル名の一部>] [--jobs N] [--out <file>]`
//!
//! - skrifa（resvg の下の依存と同じ版）は、出力だけを使い、コードは読まない。可変の書体は既定の位置で比べる。
//! - 輪郭の数と順・始めの点・向き・点の座標が全部同じことを見る。受ける違いは次の 2 つだけで、ほかの違い・壊れた字形・上限に当たる
//!   字形・読めない書体が 1 つでもあれば終わりの状態は 1。
//!   - 複合の字形のずれ。左の余白を、sumie は部品ごとに、skrifa は全体で合わせる（ADR-229 (3)。CoreText に合わせて決めた）。輪郭ごとに
//!     あるべきずれを計算し（[`Glyphs::shifts`]）、そのとおりのときだけ受ける。
//!   - CFF の座標の小数。skrifa は書体の単位の整数（小さい方）に切り捨てるので、こちらも切り捨てれば同じになるときに受ける。
//! - CFF は、どの字形も、仕様から別に書いた読み（testkit の `naive`）ともビットまで同じことを見る（skrifa の答えだけでは、1 単位に
//!   満たない間違いが分からない）。
//! - 1 点につぶれた輪郭（点が 1 つだけのものなど）は、skrifa とは比べない。glyf では、点が 2 つ以上の輪郭の数を表と比べる
//!   （ADR-229 (5)）。
//! - 「違う」に出ても sumie の間違いとは限らないもの（どれも、手元の本物の書体では出ていない）：SCALED_COMPONENT_OFFSET の部品（skrifa は
//!   ずらしを整数に丸める）、余白の差がある書体で点どうしを合わせる部品（あるべきずれを計算しない）、余白の数が足りない `hmtx`、1 倍を
//!   超える行列の深い入れ子（丸めが積もる）、1/upem から大きく離れた行列のある CFF の小数。
//! - 輪郭の向きの違い（ADR-229 (10)）は CoreText との間だけのもので、ここには出ない。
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
use skrifa::raw::tables::glyf::{Anchor, CompositeGlyphFlags, Glyf, Glyph};
use skrifa::raw::tables::hmtx::Hmtx;
use skrifa::raw::tables::loca::Loca;
use skrifa::{FontRef, GlyphId, Tag};
use sumie::fuzzing::{Check, GlyphOutline, GlyphState, OutlineOutcome, font_outlines};
use sumie::{FontKey, FontLimits, FontSet, FontSource};
use sumie_testkit::font_gen::naive::{self, Answer};
use sumie_testkit::jsonl::Line;

use crate::inject::face_count;
use crate::oracle::{SYSTEM_FONT_DIRS, font_files};

/// 同じとみなす差（書体の単位）。skrifa は glyf の座標を 26.6 の画素に丸めるので、拡大して描かせても少し残る（システムの書体での
/// 最大は 0.00113）。
const NEAR: f64 = 0.002;

pub(crate) type Point = [f64; 2];

/// 線か曲線 1 本（始めの点を含む。点の数が 2 なら線・3 なら 2 次・4 なら 3 次）。
pub(crate) type Segment = Vec<Point>;

/// 輪郭 1 つ（1 点につぶれていれば空）。
pub(crate) type Contour = Vec<Segment>;

/// 照らしの答え。並びは要約に出す順。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    /// 同じ（閉じる線を書くかどうかと、1 点につぶれた線と曲線は、[`Builder`] がそろえるので見ない）
    Same,
    /// 複合の字形の輪郭が、左の余白の扱いの差のとおりにずれる（ADR-229 (3)）
    Shifted,
    /// CFF の座標の小数を切り捨てれば同じ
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
            Kind::Shifted => "左の余白の扱いの差だけずれる",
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
pub(crate) struct Builder {
    contours: Vec<Contour>,
    start: Point,
    at: Point,
    /// 受けた座標を割る数
    scale: f64,
}

fn close_to(a: Point, b: Point) -> bool {
    (a[0] - b[0]).abs() <= NEAR && (a[1] - b[1]).abs() <= NEAR
}

impl Builder {
    pub(crate) fn new(scale: f64) -> Builder {
        Builder { scale, ..Builder::default() }
    }

    fn start(&mut self, p: Point) {
        self.end();
        self.start = p.map(|v| v / self.scale);
        self.at = self.start;
        self.contours.push(Contour::new());
    }

    fn segment(&mut self, rest: &[Point]) {
        let mut s = vec![self.at];
        s.extend(rest.iter().map(|p| p.map(|v| v / self.scale)));
        self.at = s[s.len() - 1];
        self.push(s);
    }

    fn push(&mut self, s: Segment) {
        if s.iter().any(|p| !close_to(*p, s[0]))
            && let Some(c) = self.contours.last_mut()
        {
            c.push(s);
        }
    }

    fn end(&mut self) {
        self.push(vec![self.at, self.start]);
        self.at = self.start;
    }

    pub(crate) fn finish(mut self) -> Vec<Contour> {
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

/// sumie の命令と座標（1 em の座標）から。`upem` は 1 em の単位の数。`whole` なら、小数を skrifa のように切り捨てる。
pub(crate) fn from_sumie(verbs: &[u8], coords: &[f64], upem: f64, whole: bool) -> Vec<Contour> {
    let mut b = Builder::new(1.0);
    // skrifa は 1/1024 単位に丸めてから小さい方の整数にする（出力を測った）
    let unit = |v: f64| if whole { ((v * upem * 1024.0).round() / 1024.0).floor() } else { v * upem };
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

/// 輪郭が、`shift` だけずれているほかは同じか。
fn same_contour(a: &Contour, b: &Contour, shift: Point) -> bool {
    let same = |p: &Segment, q: &Segment| {
        p.len() == q.len() && p.iter().zip(q).all(|(p, q)| close_to([p[0] - shift[0], p[1] - shift[1]], *q))
    };
    a.len() == b.len() && a.iter().zip(b).all(|(p, q)| same(p, q))
}

/// どちらも読めた字形の輪郭を比べる。`shifts` は、sumie の輪郭ごとの、あるべきずれ（sumie − skrifa）。
fn compare(ours: &[Contour], theirs: &[Contour], shifts: &[Point]) -> Kind {
    // 1 点につぶれた輪郭は、数だけを見る
    let solid: Vec<(&Contour, Point)> =
        ours.iter().zip(shifts.iter().copied()).filter(|(c, _)| !c.is_empty()).collect();
    let theirs: Vec<&Contour> = theirs.iter().filter(|c| !c.is_empty()).collect();
    if ours.len() != shifts.len()
        || solid.len() != theirs.len()
        || !solid.iter().zip(theirs).all(|((a, shift), b)| same_contour(a, b, *shift))
    {
        Kind::Different
    } else if solid.iter().all(|(_, shift)| close_to(*shift, [0.0; 2])) {
        Kind::Same
    } else {
        Kind::Shifted
    }
}

/// どちらも読めた CFF の字形を比べる。`spec` は、仕様から別に書いた読みの答え。
fn compare_cff(g: &GlyphOutline<'_>, upem: f64, theirs: &[Contour], spec: &Answer) -> Kind {
    let same = |whole| {
        let ours = from_sumie(g.verbs, g.coords, upem, whole);
        compare(&ours, theirs, &vec![[0.0; 2]; ours.len()]) == Kind::Same
    };
    if !matches!(spec, Answer::Outline(p) if p.verbs == g.verbs && p.coords == g.coords) {
        Kind::Different
    } else if same(false) {
        Kind::Same
    } else if same(true) {
        Kind::Fraction
    } else {
        Kind::Different
    }
}

/// `glyf` の字形を読むもの。
struct Glyphs<'a> {
    loca: Loca<'a>,
    glyf: Glyf<'a>,
    hmtx: Hmtx<'a>,
}

impl<'a> Glyphs<'a> {
    fn open(font: &FontRef<'a>) -> Option<Glyphs<'a>> {
        Some(Glyphs { loca: font.loca(None).ok()?, glyf: font.glyf().ok()?, hmtx: font.hmtx().ok()? })
    }

    /// 字形（空なら `None`）と、その左の余白 − xMin（空なら xMin は 0）。
    fn get(&self, g: GlyphId) -> (Option<Glyph<'a>>, f64) {
        let glyph = self.loca.get_glyf(g, &self.glyf).ok().flatten();
        let x_min = glyph.as_ref().map_or(0.0, |g| f64::from(g.x_min()));
        let gap = self.hmtx.side_bearing(g).map_or(0.0, |b| f64::from(b) - x_min);
        (glyph, gap)
    }

    /// 点が 2 つ以上の輪郭ごとの、あるべきずれ（sumie − skrifa）：単純な字形の余白の合わせに部品の行列を掛けたもの − 全体の
    /// 余白の合わせ。複合でない字形では 0 になる。点どうしを合わせる部品があって、どれかがずれるなら、計算しない（空）。
    fn shifts(&self, g: GlyphId) -> Vec<Point> {
        let (whole, mut out, mut anchored) = (self.whole(g), Vec::new(), false);
        // 字形と、そこまでの行列の、横の列（x の分が x と y に行く割合）と縦の列
        let mut left = vec![(g, [1.0, 0.0], [0.0, 1.0])];
        // 部品の数は sumie の上限（1,024）まで。輪になった部品もここで止まる
        for _ in 0..=1024 {
            let Some((g, x, y)) = left.pop() else { break };
            match self.get(g) {
                (None, _) => {}
                (Some(Glyph::Simple(s)), gap) => {
                    let mut before = -1;
                    for end in s.end_pts_of_contours().iter().map(|e| i32::from(e.get())) {
                        if end - before > 1 {
                            out.push([x[0] * gap - whole, x[1] * gap]);
                        }
                        before = end;
                    }
                }
                (Some(Glyph::Composite(c)), _) => {
                    let parts: Vec<_> = c.components().collect();
                    anchored |= parts.iter().any(|p| matches!(p.anchor, Anchor::Point { .. }));
                    left.extend(parts.iter().rev().map(|p| {
                        let t = [p.transform.xx, p.transform.yx, p.transform.xy, p.transform.yy]
                            .map(|v| f64::from(v.to_f32()));
                        let turn = |a: f64, b: f64| [x[0] * a + y[0] * b, x[1] * a + y[1] * b];
                        (GlyphId::from(p.glyph), turn(t[0], t[1]), turn(t[2], t[3]))
                    }));
                }
            }
        }
        if anchored && out.iter().any(|s| !close_to(*s, [0.0; 2])) { Vec::new() } else { out }
    }

    /// 全体の余白の合わせ：USE_MY_METRICS の部品（最後のもの）があれば、その部品のもの。
    fn whole(&self, mut g: GlyphId) -> f64 {
        for _ in 0..=1024 {
            let (Some(Glyph::Composite(c)), _) = self.get(g) else { break };
            let own = c.components().filter(|p| p.flags.contains(CompositeGlyphFlags::USE_MY_METRICS)).last();
            let Some(own) = own else { break };
            g = own.glyph.into();
        }
        self.get(g).1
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
    /// 輪郭の表がない書体と、CFF2 だけの書体（v1 の外。ADR-229 (2)）
    without: Vec<String>,
    cff2: Vec<String>,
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

    /// 書体 1 つの読みの結果を足す。`glyphs` は字形の数。
    fn count(&mut self, face: &str, read: &OutlineOutcome, glyphs: u16) {
        self.glyphs += read.glyphs;
        self.faces += usize::from(read.faces > 0);
        if let Check::Violation(what) = read.check {
            self.errors.push(format!("{face}：{what}"));
        } else if read.faces > 0 && (glyphs == 0 || read.glyphs != usize::from(glyphs)) {
            self.errors.push(format!("{face}：{glyphs} 字形のうち {} だけを読んだ", read.glyphs));
        }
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
        self.cff2.extend(other.cff2);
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
        let tables = [b"glyf", b"loca", b"CFF ", b"CFF2", b"hmtx", b"hhea", b"head", b"maxp"].map(|t| table(&font, t));
        if seen.insert(tables) {
            check_face(&mut t, &face, &source, index, &font);
        } else {
            t.repeated += 1;
        }
    }
    t
}

/// 表の一覧に書いてある位置と長さ（長さ 0 は「ない」）。中身がファイルに収まるかは見ない。
fn table(font: &FontRef<'_>, tag: &[u8; 4]) -> Option<(u32, u32)> {
    let row = font.table_directory().table_records().iter().find(|r| r.tag() == Tag::new(tag))?;
    (row.length() > 0).then(|| (row.offset(), row.length()))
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
    let glyf = if cff { None } else { Glyphs::open(font) };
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
            if cff {
                return compare_cff(g, upem, &theirs, &naive::outline((*source.data).as_ref(), index, g.glyph));
            }
            let shifts = glyf.as_ref().map_or(Vec::new(), |f| f.shifts(id));
            compare(&from_sumie(g.verbs, g.coords, upem, false), &theirs, &shifts)
        });
        t.add(face, g.glyph, chars.get(&g.glyph.into()).copied(), kind);
        if g.work > t.most.0 {
            t.most = (g.work, format!("{face}:{}", g.glyph));
        }
    });
    t.count(face, &read, glyphs);
    let has = |tag| table(font, tag).is_some();
    if read.faces > 0 {
        return;
    }
    if has(b"glyf") || has(b"CFF ") {
        // 書体の索引（単位 F）が飛ばした書体は、輪郭まで来ない
        let set = FontSet::new(std::slice::from_ref(source), &FontLimits::DEFAULT, &sumie::Never);
        let skipped =
            set.ok().and_then(|s| s.report().skipped().find(|s| s.index.is_none_or(|i| i == index)).map(|s| s.reason));
        t.errors.push(format!(
            "{face}：輪郭の表があるのに、sumie は読まない（索引が飛ばした理由 {skipped:?}・skrifa は {format:?}）"
        ));
    } else if has(b"CFF2") {
        t.cff2.push(face.into());
    } else {
        t.without.push(face.into());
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
    for (what, faces) in [("輪郭の表がない書体", &t.without), ("CFF2 だけの書体（読まない）", &t.cff2)]
    {
        if !faces.is_empty() {
            println!("{what} {}：{}", faces.len(), faces.join("・"));
        }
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
    use sumie_testkit::font_gen::glyph::{Cff, Part, USE_MY_METRICS, composite, simple};
    use sumie_testkit::font_gen::{FontBuilder, collection};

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
        assert_eq!(got.len(), 3);
        assert_eq!(got[2], Contour::new());
        assert!(same_contour(&got[0], &polygon(&[[0.0, 0.0], [500.0, 0.0], [0.0, 500.0]]), [0.0; 2]));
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
        let kind = |b: &[Contour]| compare(std::slice::from_ref(&a), b, &[[0.0; 2]]);
        let one = |b: Contour| kind(&[b]);
        assert_eq!(one(a.clone()), Kind::Same);
        assert_eq!(one(moved(&a, 0.0009, -0.0009)), Kind::Same);
        // 始めの点・向き・点の数の違いと、ずれ
        for b in [turned, polygon(&SQUARE.map(|[x, y]| [y, x])), polygon(&SQUARE[..3])] {
            assert_eq!(one(b), Kind::Different);
        }
        for (dx, dy) in [(7.0, 0.0), (0.005, 0.0), (0.0, 0.005)] {
            assert_eq!(one(moved(&a, dx, dy)), Kind::Different);
        }
        // 輪郭の過不足は、面積のないものも違い
        for b in [&[line, a.clone()][..], &[a.clone(), a.clone()], &[]] {
            assert_eq!(kind(b), Kind::Different);
        }
        // sumie だけが 1 つ多い輪郭を出した
        assert_eq!(compare(&[a.clone(), a.clone()], std::slice::from_ref(&a), &[[0.0; 2]]), Kind::Different);
        // 1 点につぶれた輪郭は、sumie の数だけがあるべき数と合えばよい
        let none = Contour::new();
        assert_eq!(compare(&[none.clone(), a.clone()], std::slice::from_ref(&a), &[[0.0; 2]; 2]), Kind::Same);
        assert_eq!(compare(&[none, a.clone()], std::slice::from_ref(&a), &[[0.0; 2]]), Kind::Different);
        assert_eq!(compare(std::slice::from_ref(&a), std::slice::from_ref(&a), &[[0.0; 2]; 2]), Kind::Different);
    }

    #[test]
    fn only_the_expected_shift_is_accepted() {
        let a = polygon(&SQUARE);
        let ours = [a.clone(), moved(&a, 200.0, 0.0)];
        let shifts = [[-7.0, 0.0], [2.0, 3.0]];
        let theirs = |x: f64, y: f64, z: f64| [moved(&a, x, 0.0), moved(&a, 200.0 + y, z)];
        assert_eq!(compare(&ours, &theirs(7.0, -2.0, -3.0), &shifts), Kind::Shifted);
        // ずれるはずなのにずれていない・逆・別の輪郭の量
        for theirs in [theirs(0.0, 0.0, 0.0), theirs(-7.0, 2.0, 3.0), theirs(-2.0, 7.0, 0.0), theirs(7.0, 0.0, 0.0)] {
            assert_eq!(compare(&ours, &theirs, &shifts), Kind::Different);
        }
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
        assert_eq!(compare(&line, &quad, &[[0.0; 2]]), Kind::Different);
        assert_eq!(compare(&quad, &cubic, &[[0.0; 2]]), Kind::Different);
    }

    /// 四角（左の端が x、幅 100）。
    fn square(x: i16) -> Vec<u8> {
        simple(&[&[(x, 0, true), (x + 100, 0, true), (x + 100, 100, true), (x, 100, true)]])
    }

    /// 左の余白と頭の xMin が違う部品を持つ複合の字形を、sumie と skrifa の両方で読む。
    #[test]
    fn side_bearings_explain_the_shift_of_composites() {
        let whole = |parts: &[Part]| composite([10, 0, 400, 100], parts);
        // 1：余白どおり、2：xMin 10・余白 40（sumie は部品としても +30 ずらす）。後ろの複合は、頭の xMin がどれも 10
        let glyphs: [(i16, Vec<u8>, &[Point]); 16] = [
            (0, Vec::new(), &[]),
            (10, square(10), &[[0.0, 0.0]]),
            (40, square(10), &[[0.0, 0.0]]),
            (10, whole(&[Part::at(1, 0, 0), Part::at(2, 200, 0)]), &[[0.0, 0.0], [30.0, 0.0]]),
            // 全体の余白の差が 5
            (15, whole(&[Part::at(1, 0, 0), Part::at(2, 200, 0)]), &[[-5.0, 0.0], [25.0, 0.0]]),
            // 0.5 倍・90 度の回転・入れ子
            (10, whole(&[Part::at(2, 0, 0).matrix(&[8192])]), &[[15.0, 0.0]]),
            (10, whole(&[Part::at(2, 300, 0).matrix(&[0, 16384, -16384, 0])]), &[[0.0, 30.0]]),
            (10, whole(&[Part::at(5, 50, 0).matrix(&[8192]), Part::at(1, 0, 0)]), &[[7.5, 0.0], [0.0, 0.0]]),
            // USE_MY_METRICS の部品の差（30）が全体の差になる
            (10, whole(&[Part::at(2, 0, 0).flags(USE_MY_METRICS), Part::at(1, 200, 0)]), &[[0.0, 0.0], [-30.0, 0.0]]),
            // 点が 1 つの輪郭は数えない
            (0, simple(&[&[(0, 0, true)], &[(50, 0, true), (90, 0, true), (90, 40, true)]]), &[[0.0, 0.0]]),
            // USE_MY_METRICS が 2 つなら後ろのもの、複合の部品ならその中のもの、空の字形なら余白そのもの
            (
                10,
                whole(&[Part::at(2, 0, 0).flags(USE_MY_METRICS), Part::at(1, 200, 0).flags(USE_MY_METRICS)]),
                &[[30.0, 0.0], [0.0, 0.0]],
            ),
            (10, whole(&[Part::at(8, 0, 0).flags(USE_MY_METRICS)]), &[[0.0, 0.0], [-30.0, 0.0]]),
            (20, Vec::new(), &[]),
            (10, whole(&[Part::at(12, 0, 0).flags(USE_MY_METRICS), Part::at(1, 0, 0)]), &[[-20.0, 0.0]]),
            // 行列を掛ける順：縦だけ 0.5 倍にしてから 90 度
            (10, whole(&[Part::at(2, 0, 0).matrix(&[16384, 8192])]), &[[30.0, 0.0]]),
            (10, whole(&[Part::at(14, 300, 0).matrix(&[0, 16384, -16384, 0])]), &[[0.0, 30.0]]),
        ];
        let metrics: Vec<(u16, i16)> = glyphs.iter().map(|g| (500, g.0)).collect();
        let tables: Vec<Vec<u8>> = glyphs.iter().map(|g| g.1.clone()).collect();
        let file = FontBuilder::new(1000, &metrics).with_glyf(&tables, true).build();
        let font = FontRef::new(&file).expect("書体");
        let read = Glyphs::open(&font).expect("glyf");
        for (g, (_, _, want)) in (0u16..).zip(&glyphs) {
            assert_eq!(read.shifts(g.into()), *want, "字形 {g}");
        }
        let t = check_bytes("parts.ttf", file.clone());
        assert_eq!(t.verdict(), Ok(()), "{:?}", t.lines);
        assert_eq!(t.kinds.into_iter().collect::<Vec<_>>(), [(Kind::Same, 5), (Kind::Shifted, 11)]);

        // 点どうしを合わせる部品：余白の差がなければ比べ、あれば量を計算しない（「違う」になる）
        let tables = [square(10), whole(&[Part::at(0, 0, 0), Part::anchored(0, 2, 0)])];
        for (bearing, kind) in [(10, Kind::Same), (40, Kind::Different)] {
            let file = FontBuilder::new(1000, &[(500, bearing), (500, 10)]).with_glyf(&tables, true).build();
            let t = check_bytes("anchored.ttf", file);
            assert_eq!(t.kinds.get(&kind), Some(if bearing == 10 { &2 } else { &1 }), "{:?}", t.lines);
        }
    }

    #[test]
    fn cff_is_checked_against_the_independent_reader() {
        // 小数のある字形と、整数だけの字形（16 倍で描かせると 16.16 からあふれる）
        let cff = Cff::new(&[
            "endchar",
            "10.5 20.25 rmoveto 100 hlineto 100 vlineto endchar",
            "10 30000 rmoveto 100 hlineto 100 vlineto endchar",
        ]);
        let file = FontBuilder::new(1000, &[(500, 0); 3]).with_cff(&cff).build();
        let t = check_bytes("cff.otf", file.clone());
        assert_eq!(t.verdict(), Ok(()), "{:?}", t.lines);
        assert_eq!(t.kinds.into_iter().collect::<Vec<_>>(), [(Kind::Same, 2), (Kind::Fraction, 1)]);

        // sumie の答えが別に書いた読みと小数だけ違えば、skrifa とは同じでも（sumie も小数を落としたとき）受けない
        let spec = naive::outline(&file, 0, 1);
        let Answer::Outline(right) = &spec else { panic!("{spec:?}") };
        let theirs = from_sumie(&right.verbs, &right.coords, 1000.0, true);
        let kind = |coords: &[f64], theirs: &[Contour], spec: &Answer| {
            let verbs = &right.verbs;
            let g = GlyphOutline { face: 0, glyph: 1, state: GlyphState::Read, verbs, coords, bounds: None, work: 0 };
            compare_cff(&g, 1000.0, theirs, spec)
        };
        let near: Vec<f64> = right.coords.iter().map(|v| v + 0.0001).collect();
        let whole: Vec<f64> = right.coords.iter().map(|v| (v * 1000.0).floor() / 1000.0).collect();
        assert_eq!(kind(&right.coords, &theirs, &spec), Kind::Fraction);
        assert_eq!(kind(&near, &theirs, &spec), Kind::Different);
        assert_eq!(kind(&whole, &theirs, &spec), Kind::Different);
        assert_eq!(kind(&right.coords, &theirs, &Answer::Unknown), Kind::Different);
        assert_eq!(kind(&right.coords, &theirs[..0], &spec), Kind::Different);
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
        let font = |upem| FontBuilder::new(upem, &[(500, 0)]).with_empty_outlines();
        // 2 つ目からの書体も読む
        let t = check_bytes("two.ttc", collection(&[font(1000), font(2048)]));
        assert_eq!((t.errors.clone(), t.faces, t.repeated, t.glyphs), (Vec::new(), 2, 0, 2));
        assert_eq!((t.verdict(), t.lines), (Ok(()), Vec::new()));
        // 2 つ目が 1 つ目と同じ表を指す TTC では、2 つ目を飛ばす
        let mut shared = collection(&[font(1000), font(1000)]);
        shared.copy_within(12..16, 16);
        let t = check_bytes("shared.ttc", shared);
        assert_eq!((t.faces, t.repeated, t.glyphs), (1, 1, 1));
        // 長さがファイルの外まで伸びた表は、skrifa だけが読めない（黙って飛ばさない）
        let mut long = font(1000).build();
        let at = long.windows(4).position(|w| w == b"glyf").expect("表の一覧にある");
        long[at + 12..at + 16].copy_from_slice(&0x00ff_ffffu32.to_be_bytes());
        assert!(check_bytes("long.ttf", long).verdict().is_err());
        // 輪郭の表のない書体は、数えるだけ。CFF2 だけの書体も
        let bare = || font(1000).without(b"glyf").without(b"loca");
        let zero = bare().table(b"glyf", Vec::new()).table(b"loca", vec![0; 4]);
        let faces = [font(1000), bare(), zero, bare().table(b"CFF2", vec![2; 40])];
        let t = check_bytes("some.ttc", collection(&faces));
        assert_eq!((t.faces, t.without.len(), t.cff2.len(), t.verdict()), (1, 2, 1, Ok(())));
        assert!(check_bytes("none.ttf", bare().build()).verdict().is_err());
        // 輪郭の表があるのに読めない書体は、ほかの書体が読めても誤り
        let two = |second| collection(&[font(1000), second]);
        // 2 つ目の書体の `glyf` の位置だけを、ファイルの外にする
        let mut outside = two(font(1000));
        let at = outside.windows(4).rposition(|w| w == b"glyf").expect("表の一覧にある");
        outside[at + 8..at + 12].copy_from_slice(&0x00ff_ffffu32.to_be_bytes());
        for bad in [
            two(bare().table(b"CFF ", vec![0xff; 40])),
            two(font(1000).without(b"loca")),
            two(font(1000).without(b"head")),
            outside,
        ] {
            let t = check_bytes("bad.ttc", bad);
            assert_eq!((t.faces, t.errors.len()), (1, 1), "{:?}", t.errors);
            assert!(t.verdict().is_err());
        }
        // 書体が 1 つもない TTC・切れた TTC・フォントでないもの
        let mut empty = collection(&[font(1000)]);
        empty[8..12].fill(0);
        let mut many = collection(&[font(1000)]);
        many[8..12].fill(0xff);
        for bytes in [empty, many, b"not a font".to_vec()] {
            assert_eq!(check_bytes("odd", bytes).errors.len(), 1);
        }
        // 読みの途中で止まったもの
        let read = |check, faces, glyphs| OutlineOutcome {
            check,
            faces,
            glyphs,
            broken: 0,
            complex: 0,
            counted_peak: 0,
            charged_total: 0,
            charges: 0,
            work: 0,
            cancelled: false,
        };
        let count = |read, glyphs| {
            let mut t = Tally::default();
            t.count("a#0", &read, glyphs);
            (t.faces, t.glyphs, t.errors.len())
        };
        assert_eq!(count(read(Check::Ok, 1, 7), 7), (1, 7, 0));
        assert_eq!(count(read(Check::Ok, 0, 0), 7), (0, 0, 0));
        assert_eq!(count(read(Check::Ok, 1, 6), 7), (1, 6, 1));
        assert_eq!(count(read(Check::Ok, 1, 0), 0), (1, 0, 1));
        assert_eq!(count(read(Check::Violation("違反"), 1, 7), 7), (1, 7, 1));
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
