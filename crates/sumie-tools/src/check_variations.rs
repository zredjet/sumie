//! `check-variations`：可変の書体の照らし（M5 の単位 V）。書体ごとに、軸の端・間・名前つきの実体で、座標・輪郭・送り・高さを、sumie と
//! skrifa の両方で読んで比べる。
//!
//! `check-variations [--fonts system|<dir>] [--list <道の一覧>] [--filter <ファイル名の一部>] [--jobs N] [--glyphs N] [--out <file>]`
//!
//! - skrifa（resvg の下の依存と同じ版）は、出力だけを使い、コードは読まない。軸の値は全部 `font-variation-settings` で渡す（CSS の値からの
//!   写しは、Chrome の答えと照らした単体の試験が見る）。
//! - 座標・送り・x の高さ・大文字の高さは同じ数、輪郭は点ごとに [`NEAR`] の内で同じことを見る。輪郭は、仕様から別に書いた読み（testkit の
//!   `naive_var`）とはビットまで同じことを見る。
//! - 受ける違いは 2 つだけ：複合の字形の左の余白の扱いの差（ADR-229 (3)）と、部品のずらしの差分と原点（仮の点の 1 つ目）の差分を
//!   skrifa が整数に丸めること。輪郭ごとにあるべきずれを、仮の点の動きも入れて計算し、そのとおりのときだけ受ける。
//!
//! システムの書体から作った結果は手元（`local/`）だけに置き、リポジトリに入れない。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use skrifa::instance::{Location, Size};
use skrifa::outline::DrawSettings;
use skrifa::raw::TableProvider as _;
use skrifa::raw::tables::glyf::{Anchor, CompositeGlyphFlags, Glyph};
use skrifa::{FontRef, GlyphId, MetadataProvider as _, Tag};
use sumie::fuzzing::{Check, GlyphState, VarAsk, VarGlyph, font_variations};
use sumie::{FontKey, FontSource};
use sumie_testkit::font_gen::naive::{Answer, varied};
use sumie_testkit::font_gen::naive_var::{Ask, Counts, VarFace};
use sumie_testkit::jsonl::Line;

use crate::check_outlines::{Builder, Contour, Point, from_sumie};
use crate::inject::face_count;
use crate::oracle::{SYSTEM_FONT_DIRS, font_files};

/// 輪郭の点の差の上限（書体の単位）。skrifa は 26.6 の画素に丸めるので、16 倍で描かせても 1/1024 単位の丸めが残り、組ごとの丸めも
/// 積もる（手元の書体の最大は、組の多い Roboto Flex の 0.020。同じ点は、fontTools の小数の答えとは 0.0005 までで合う）。
const NEAR: f64 = 0.03;

/// 軸の値の組 1 つ：何の組かと、軸ごとの値。
type Place = (String, Vec<([u8; 4], f64)>);

/// 試す軸の値：軸ごとの端・全部の端・全部の間・名前つきの実体（間を空けて 8 つまで）。
fn places(font: &FontRef<'_>) -> Vec<Place> {
    let axes: Vec<_> = font
        .axes()
        .iter()
        .map(|a| {
            (a.tag().to_be_bytes(), f64::from(a.min_value()), f64::from(a.default_value()), f64::from(a.max_value()))
        })
        .collect();
    let all = |f: &dyn Fn(usize, f64, f64, f64) -> f64| -> Vec<([u8; 4], f64)> {
        axes.iter().enumerate().map(|(k, a)| (a.0, f(k, a.1, a.2, a.3))).collect()
    };
    let mut out: Vec<Place> = vec![
        ("全部が最小".into(), all(&|_, min, _, _| min)),
        ("全部が最大".into(), all(&|_, _, _, max| max)),
        ("小さい方の間".into(), all(&|_, min, d, _| min + (d - min) * 0.37)),
        ("大きい方の間".into(), all(&|_, _, d, max| d + (max - d) * 0.61)),
        (
            "交互の間".into(),
            all(&|k, min, d, max| if k % 2 == 0 { d + (max - d) * 0.25 } else { d - (d - min) * 0.83 }),
        ),
    ];
    for (k, axis) in axes.iter().enumerate() {
        let name = String::from_utf8_lossy(&axis.0);
        out.push((format!("{name} が最小"), all(&|i, min, d, _| if i == k { min } else { d })));
        out.push((format!("{name} が最大"), all(&|i, _, d, max| if i == k { max } else { d })));
    }
    let instances: Vec<_> = font.named_instances().iter().collect();
    let step = instances.len().div_ceil(8).max(1);
    for (k, i) in instances.iter().enumerate().step_by(step) {
        let values = axes.iter().zip(i.user_coords()).map(|(a, v)| (a.0, f64::from(v))).collect();
        out.push((format!("実体 {k}"), values));
    }
    // 同じ値の組は 1 度だけ
    let mut kept: Vec<Place> = Vec::new();
    for p in out {
        if !kept.iter().any(|k| k.1 == p.1) {
            kept.push(p);
        }
    }
    kept
}

/// 照らしの答え。並びは要約に出す順。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Same,
    /// 輪郭が、計算したとおりにずれる（複合の字形の左の余白の扱いの差と、skrifa の丸め）
    Shifted,
    BothBroken,
    Coords,
    Outline,
    Naive,
    Advance,
    Heights,
    Broken,
    TooComplex,
    OnlySumie,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Same => "同じ",
            Kind::Shifted => "計算したとおりのずれ（左の余白の扱いと、skrifa の丸め）",
            Kind::BothBroken => "どちらも読めない",
            Kind::Coords => "座標が違う",
            Kind::Outline => "輪郭が違う",
            Kind::Naive => "別に書いた読みと違う",
            Kind::Advance => "送りが違う",
            Kind::Heights => "高さが違う",
            Kind::Broken => "sumie だけが読めない",
            Kind::TooComplex => "字形ごとの上限に当たる",
            Kind::OnlySumie => "skrifa だけが読めない",
        }
    }

    fn explained(self) -> bool {
        matches!(self, Kind::Same | Kind::Shifted)
    }
}

/// 輪郭の線と曲線のうち、[`NEAR`] より大きいもの。丸めで片方だけが 1 点につぶれた線を、もう片方からも除くのに使う。
fn long(c: &Contour) -> Vec<&Vec<Point>> {
    let far = |s: &[Point], p: &Point| (p[0] - s[0][0]).abs().max((p[1] - s[0][1]).abs()) > NEAR;
    c.iter().filter(|s| s.iter().any(|p| far(s, p))).collect()
}

/// 輪郭どうしの、点の差の最大（ずれ `shifts` を除く）と、その点（ずれを除いた sumie のものと、skrifa のもの）。形が違えば `None`。
fn deviation(ours: &[Contour], theirs: &[Contour], shifts: &[Point]) -> Option<(f64, [Point; 2])> {
    // 1 点につぶれた輪郭は見ない
    let solid: Vec<_> = ours.iter().zip(shifts).filter(|(c, _)| !c.is_empty()).collect();
    let theirs: Vec<_> = theirs.iter().filter(|c| !c.is_empty()).collect();
    if ours.len() != shifts.len() || solid.len() != theirs.len() {
        return None;
    }
    let mut most = (0.0f64, [[0.0; 2]; 2]);
    for ((sa, shift), sb) in solid.into_iter().zip(theirs) {
        let (mut a, mut b): (Vec<_>, Vec<_>) = (sa.iter().collect(), sb.iter().collect());
        if a.len() != b.len() {
            (a, b) = (long(sa), long(sb));
        }
        if a.len() != b.len() {
            return None;
        }
        for (p, q) in a.into_iter().zip(b) {
            if p.len() != q.len() {
                return None;
            }
            for (p, q) in p.iter().zip(q) {
                let p = [p[0] - shift[0], p[1] - shift[1]];
                let d = (p[0] - q[0]).abs().max((p[1] - q[1]).abs());
                if d > most.0 {
                    most = (d, [p, *q]);
                }
            }
        }
    }
    Some(most)
}

/// 整数に丸める（半分は大きい方へ）。
fn rounded(v: f64) -> f64 {
    (v + 0.5).floor()
}

/// 点が 2 つ以上の輪郭ごとの、あるべきずれ（sumie − skrifa）。`gap` は字形ごとの（左の余白 − 頭の xMin − 原点の動き）。sumie は、
/// 単純な字形をそれぞれ `gap` だけ、複合の字形をそれぞれ（−原点の動き）だけずらし、skrifa は字形の全体の `gap` だけをずらす。
/// 点どうしを合わせる部品があって、どれかがずれるなら、計算しない（空）。
///
/// `moves` は字形ごとの点の動き（複合の字形では、部品の順の、ずらしの動き）。skrifa はこれを整数に丸める（出力を測った）。
fn shifts(
    font: &FontRef<'_>,
    g: GlyphId,
    gap: &dyn Fn(GlyphId) -> f64,
    moves: &BTreeMap<usize, Vec<(f64, f64)>>,
) -> Vec<Point> {
    let (Ok(loca), Ok(glyf)) = (font.loca(None), font.glyf()) else { return Vec::new() };
    let get = |g| loca.get_glyf(g, &glyf).ok().flatten();
    let mut whole = g;
    for _ in 0..=1024 {
        let Some(Glyph::Composite(c)) = get(whole) else { break };
        let own = c.components().filter(|p| p.flags.contains(CompositeGlyphFlags::USE_MY_METRICS)).last();
        let Some(own) = own else { break };
        whole = own.glyph.into();
    }
    // 原点の動きも、整数に丸める（単純な字形は、送りの表のある書体だけ。出力を測った）
    let rounds = matches!(get(whole), Some(Glyph::Composite(_))) || font.hvar().is_ok();
    let origin = moves.get(&(whole.to_u32() as usize)).filter(|_| rounds).map_or(0.0, |m| m[m.len() - 4].0);
    let head = rounded(origin) - origin;
    let whole = gap(whole) - head;
    let (mut out, mut anchored) = (Vec::new(), false);
    let mut left = vec![(g, [1.0, 0.0], [0.0, 1.0], [0.0; 2])];
    for _ in 0..=1024 {
        let Some((g, x, y, cut)) = left.pop() else { break };
        match get(g) {
            None => {}
            Some(Glyph::Simple(s)) => {
                let (gap, mut before) = (gap(g), -1);
                for end in s.end_pts_of_contours().iter().map(|e| i32::from(e.get())) {
                    if end - before > 1 {
                        out.push([cut[0] + x[0] * gap - whole, cut[1] + x[1] * gap]);
                    }
                    before = end;
                }
            }
            Some(Glyph::Composite(c)) => {
                let parts: Vec<_> = c.components().collect();
                let drift = moves.get(&(g.to_u32() as usize)).map_or(0.0, |m| m[m.len() - 4].0);
                let cut = [cut[0] - x[0] * drift, cut[1] - x[1] * drift];
                anchored |= parts.iter().any(|p| matches!(p.anchor, Anchor::Point { .. }));
                left.extend(parts.iter().enumerate().rev().map(|(k, p)| {
                    let t =
                        [p.transform.xx, p.transform.yx, p.transform.xy, p.transform.yy].map(|v| f64::from(v.to_f32()));
                    let turn = |a: f64, b: f64| [x[0] * a + y[0] * b, x[1] * a + y[1] * b];
                    let by = moves.get(&(g.to_u32() as usize)).and_then(|m| m.get(k)).copied().unwrap_or_default();
                    // 丸めで落ちた分を、外の部品の行列に通す（自分の行列を通すずらしは数えない）
                    let rest = turn(by.0 - rounded(by.0), by.1 - rounded(by.1));
                    let cut = [cut[0] + rest[0], cut[1] + rest[1]];
                    (GlyphId::from(p.glyph), turn(t[0], t[1]), turn(t[2], t[3]), cut)
                }));
            }
        }
    }
    let far = |s: &Point| s[0].abs() > NEAR || s[1].abs() > NEAR;
    if anchored && out.iter().any(far) { Vec::new() } else { out }
}

#[derive(Debug, Default)]
struct Tally {
    faces: usize,
    places: usize,
    glyphs: usize,
    /// 1 つの字形の、手間・組の数・差分の数の最大と、その字形
    work: (u64, String),
    tuples: (usize, String),
    deltas: (usize, String),
    /// 同じとした輪郭の、点の差の最大
    deviation: (f64, String),
    kinds: BTreeMap<Kind, usize>,
    samples: BTreeMap<Kind, Vec<String>>,
    lines: Vec<String>,
    errors: Vec<String>,
}

fn larger<T: PartialOrd>(to: &mut (T, String), v: T, what: impl FnOnce() -> String) {
    if v > to.0 {
        *to = (v, what());
    }
}

impl Tally {
    fn add(&mut self, at: &str, place: &str, kind: Kind, detail: String) {
        *self.kinds.entry(kind).or_default() += 1;
        if kind.explained() {
            return;
        }
        let samples = self.samples.entry(kind).or_default();
        if samples.len() < 4 {
            samples.push(format!("{at}（{place}）{detail}"));
        }
        let line = Line::new().str("glyph", at).str("place", place).str("kind", kind.name()).str("detail", detail);
        self.lines.push(line.to_json());
    }

    fn join(&mut self, other: Tally) {
        self.faces += other.faces;
        self.places += other.places;
        self.glyphs += other.glyphs;
        larger(&mut self.work, other.work.0, || other.work.1);
        larger(&mut self.tuples, other.tuples.0, || other.tuples.1);
        larger(&mut self.deltas, other.deltas.0, || other.deltas.1);
        larger(&mut self.deviation, other.deviation.0, || other.deviation.1);
        for (k, n) in other.kinds {
            *self.kinds.entry(k).or_default() += n;
        }
        for (k, s) in other.samples {
            let all = self.samples.entry(k).or_default();
            all.extend(s);
            all.truncate(8);
        }
        self.lines.extend(other.lines);
        self.errors.extend(other.errors);
    }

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

/// `glyf` の可変の書体 1 つを、軸の値の組 1 つで照らす。
fn check_place(name: &str, data: &Arc<Vec<u8>>, index: u32, place: &Place, most: u32) -> Tally {
    let mut t = Tally { places: 1, ..Tally::default() };
    let face = format!("{name}#{index}");
    let Ok(font) = FontRef::from_index(data, index) else { return t };
    let source = FontSource { key: FontKey([0; 32]), data: data.clone() };
    let settings = place.1.iter().map(|(tag, v)| (Tag::new(tag), *v as f32));
    let location: Location = font.axes().location(settings);
    let coords: Vec<i16> = location.coords().iter().map(|c| c.to_bits()).collect();
    let naive = VarFace::open(data, index);
    let ask = Ask { settings: place.1.clone(), ..Ask::default() };
    let upem = font.head().map_or(1.0, |h| f64::from(h.units_per_em()));
    let glyphs = u32::from(font.maxp().map_or(0, |m| m.num_glyphs()));
    let outlines = font.outline_glyphs();
    let size = Size::new((upem * 16.0) as f32);
    let metrics = font.glyph_metrics(Size::unscaled(), &location);
    let bearing = font.glyph_metrics(Size::unscaled(), skrifa::instance::LocationRef::default());
    let heights = font.metrics(Size::unscaled(), &location);
    let glyf_table = font.loca(None).ok().zip(font.glyf().ok());
    let list = [VarAsk {
        weight: ask.weight,
        stretch: ask.stretch,
        style: (0, 0.0),
        size: ask.size,
        optical: ask.optical,
        settings: &ask.settings,
    }];
    let mut first = true;
    let read =
        font_variations(&source, Some(index), &list, 0..glyphs.min(most), &sumie::Never, &mut |g: &VarGlyph<'_>| {
            let o = &g.outline;
            let at = format!("{face}:{}", o.glyph);
            let moved = coords.iter().any(|c| *c != 0);
            if (if moved { &coords[..] } else { &[] }) != g.coords {
                return t.add(&at, &place.0, Kind::Coords, format!("{:?} と {coords:?}", g.coords));
            }
            if std::mem::take(&mut first) {
                let of = |v: Option<f32>| v.map(f64::from).filter(|v| *v > 0.0);
                let ours = [g.heights[2], g.heights[3]].map(|v| Some(f64::from(v)).filter(|v| *v > 0.0));
                let same = |a: Option<f64>, b: Option<f64>| match (a, b) {
                    (Some(a), Some(b)) => (a - b).abs() <= 0.5,
                    (a, b) => a == b,
                };
                // 書いていない高さに、skrifa は差分だけを足す。sumie は書いていないままにする
                let theirs = [(2, heights.x_height), (3, heights.cap_height)]
                    .map(|(k, v)| of(v).filter(|_| g.default_heights[k] > 0));
                if !(same(ours[0], theirs[0]) && same(ours[1], theirs[1])) {
                    t.add(&at, &place.0, Kind::Heights, format!("{ours:?} と {theirs:?}"));
                }
            }
            // 別に書いた読み。通った字形ごとの、点の動きを覚える
            let mut moves_of: BTreeMap<usize, Vec<(f64, f64)>> = BTreeMap::new();
            let mut counts = Counts::default();
            let spec = varied(data, index, o.glyph, &mut |g, points, contours| {
                let moves = match &naive {
                    Some(n) if moved => n.moves(&mut counts, g, points, contours, &coords)?,
                    _ => vec![(0.0, 0.0); points.len()],
                };
                moves_of.insert(g, moves.clone());
                Some(moves)
            });
            larger(&mut t.tuples, counts.tuples, || at.clone());
            larger(&mut t.deltas, counts.deltas, || at.clone());
            larger(&mut t.work, o.work.max(g.advance_work), || at.clone());
            let id = GlyphId::from(o.glyph);
            let mut pen = Builder::new(16.0);
            let theirs =
                outlines.get(id).is_some_and(|v| v.draw(DrawSettings::unhinted(size, &location), &mut pen).is_ok());
            let kind = match (o.state, theirs) {
                (GlyphState::TooComplex, _) => Kind::TooComplex,
                (GlyphState::Broken, true) => Kind::Broken,
                (GlyphState::Broken, false) => Kind::BothBroken,
                (GlyphState::Read, false) => Kind::OnlySumie,
                (GlyphState::Read, true) => {
                    if !matches!(&spec, Answer::Outline(p) if p.verbs == o.verbs && p.coords == o.coords) {
                        Kind::Naive
                    } else {
                        let gap = |g: GlyphId| {
                            let head = glyf_table.as_ref().and_then(|(l, t)| l.get_glyf(g, t).ok().flatten());
                            let x_min = head.map_or(0.0, |g| f64::from(g.x_min()));
                            let own = bearing.left_side_bearing(g).map_or(0.0, |b| f64::from(b) - x_min);
                            own - moves_of.get(&(g.to_u32() as usize)).map_or(0.0, |m| m[m.len() - 4].0)
                        };
                        let shifts = shifts(&font, id, &gap, &moves_of);
                        let far = deviation(&from_sumie(o.verbs, o.coords, upem, false), &pen.finish(), &shifts);
                        match far {
                            Some((d, _)) if d <= NEAR => {
                                larger(&mut t.deviation, d, || at.clone());
                                if shifts.iter().all(|s| s[0].abs() <= NEAR && s[1].abs() <= NEAR) {
                                    Kind::Same
                                } else {
                                    Kind::Shifted
                                }
                            }
                            far => return t.add(&at, &place.0, Kind::Outline, format!("差 {far:?}")),
                        }
                    }
                }
            };
            t.add(&at, &place.0, kind, String::new());
            let (ours, theirs) = (g.advance.map(f64::from), metrics.advance_width(id).map(f64::from));
            if ours != theirs {
                t.add(&at, &place.0, Kind::Advance, format!("{ours:?} と {theirs:?}"));
            }
        });
    t.glyphs = read.glyphs;
    if let Check::Violation(what) = read.check {
        t.errors.push(format!("{face}（{}）：{what}", place.0));
    } else if read.glyphs == 0 {
        t.errors.push(format!("{face}（{}）：sumie は読まない", place.0));
    }
    t
}

pub fn run(args: &[String]) -> Result<(), String> {
    use crate::corpus::{arg, check_args, num_arg};
    check_args(args, &["--fonts", "--list", "--filter", "--jobs", "--glyphs", "--out"], &[], 0)?;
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
    let most = num_arg::<u32>(args, "--glyphs", 65_536)?;
    let (jobs, mut faces) = (num_arg::<usize>(args, "--jobs", 4)?.max(1), 0usize);
    // 仕事は（書体, 軸の値の組）ごとに分ける
    let mut work = Vec::new();
    for path in &files {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let data = Arc::new(std::fs::read(path).map_err(|e| format!("{name}：{e}"))?);
        for index in 0..face_count(&data) {
            let Ok(font) = FontRef::from_index(&data, index) else { continue };
            if font.fvar().is_err() || font.glyf().is_err() {
                continue;
            }
            faces += 1;
            work.extend(places(&font).into_iter().map(|p| (name.clone(), data.clone(), index, p)));
        }
    }
    let (next, results) = (AtomicUsize::new(0), Mutex::new(Vec::new()));
    std::thread::scope(|s| {
        for _ in 0..jobs {
            s.spawn(|| {
                while let Some((k, (name, data, index, place))) =
                    Some(next.fetch_add(1, Ordering::Relaxed)).and_then(|k| Some((k, work.get(k)?)))
                {
                    let t = check_place(name, data, *index, place, most);
                    results.lock().unwrap_or_else(|e| e.into_inner()).push((k, t));
                }
            });
        }
    });
    let mut results = results.into_inner().unwrap_or_else(|e| e.into_inner());
    results.sort_by_key(|(k, _)| *k);
    let mut t = Tally { faces, ..Tally::default() };
    for (_, one) in results {
        t.join(one);
    }

    for e in &t.errors {
        println!("誤り：{e}");
    }
    println!("可変の glyf の書体 {}・軸の値の組 {}・字形 {}", t.faces, t.places, t.glyphs);
    println!(
        "1 字形の最大：手間 {}（{}）・組 {}（{}）・差分 {}（{}）",
        t.work.0, t.work.1, t.tuples.0, t.tuples.1, t.deltas.0, t.deltas.1
    );
    println!("同じとした輪郭の、点の差の最大 {:.5} 単位（{}）", t.deviation.0, t.deviation.1);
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
    use sumie_testkit::font_gen::var::var_seeds;

    use super::*;

    /// 種の書体を、全部の軸の値の組で照らした答え。
    fn seed(name: &str) -> Tally {
        let data = var_seeds().into_iter().find(|s| s.0 == name).unwrap().1;
        let data = Arc::new(data);
        let mut t = Tally::default();
        for place in places(&FontRef::from_index(&data, 0).unwrap()) {
            t.join(check_place(name, &data, 0, &place, 5));
        }
        t
    }

    /// 組み立てた書体が skrifa と合う：原点が動く単純な字形と複合の字形も、計算したずれのとおり。見ない字形は、点どうしの合わせ（5。
    /// ずれを計算しない）・ずらしに行列を掛ける部品（6。skrifa は列の長さを掛ける）・点のない輪郭（7。skrifa は読まない）。
    #[test]
    fn built_fonts_match_skrifa() {
        for name in ["plain", "phantom", "map-1"] {
            let t = seed(name);
            assert_eq!(t.verdict(), Ok(()), "{name}：{:?}", t.samples);
            let n = |k| t.kinds.get(&k).copied().unwrap_or(0);
            assert!(n(Kind::Same) >= 40 && n(Kind::Shifted) >= 4, "{name}：{:?}", t.kinds);
        }
    }

    #[test]
    fn deviation_removes_only_the_expected_shift() {
        let line = |x: f64| -> Contour { vec![vec![[x, 0.0], [x + 9.0, 0.0]], vec![[x + 9.0, 0.0], [x, 0.0]]] };
        let far = |a: &[Contour], b: &[Contour], s: &[Point]| deviation(a, b, s).map(|d| d.0);
        assert_eq!(far(&[line(5.0)], &[line(3.0)], &[[2.0, 0.0]]), Some(0.0));
        assert_eq!(far(&[line(5.0)], &[line(3.0)], &[[0.0, 0.0]]), Some(2.0));
        assert_eq!(far(&[line(5.0), line(0.0)], &[line(5.0), line(0.0)], &[[0.0, 0.0], [0.0, 0.25]]), Some(0.25));
        // 1 点につぶれた輪郭は飛ばす。輪郭か点かずれの数が違えば、比べられない
        assert_eq!(far(&[vec![], line(1.0)], &[line(1.0)], &[[9.0, 9.0], [0.0, 0.0]]), Some(0.0));
        assert_eq!(far(&[line(1.0)], &[], &[[0.0, 0.0]]), None);
        assert_eq!(far(&[line(1.0)], &[line(1.0)], &[]), None);
        assert_eq!(far(&[line(1.0)], &[line(1.0)[..1].to_vec()], &[[0.0, 0.0]]), None);
        // 丸めで片方だけがつぶれた短い線は飛ばす。長い線の過不足は違い
        let bent = |x: f64| -> Contour {
            vec![vec![[0.0, 0.0], [9.0, 0.0]], vec![[9.0, 0.0], [9.0, x]], vec![[9.0, x], [0.0, 0.0]]]
        };
        assert_eq!(far(&[bent(0.004)], &[line(0.0)], &[[0.0, 0.0]]), Some(0.004));
        assert_eq!(far(&[bent(0.04)], &[line(0.0)], &[[0.0, 0.0]]), None);
        assert_eq!([rounded(0.5), rounded(-0.5), rounded(-0.51)], [1.0, 0.0, -1.0]);
    }

    /// 理由の分からない違いが 1 つでもあれば、また 1 つも読まなければ誤り。
    #[test]
    fn verdict_fails_on_unexplained() {
        assert!(Tally::default().verdict().is_err());
        let mut t = Tally { glyphs: 1, ..Tally::default() };
        t.add("a", "b", Kind::Shifted, String::new());
        assert_eq!((t.verdict(), t.lines.len()), (Ok(()), 0));
        t.add("a", "b", Kind::Advance, String::new());
        assert!(t.verdict().is_err() && t.lines.len() == 1);
    }
}
