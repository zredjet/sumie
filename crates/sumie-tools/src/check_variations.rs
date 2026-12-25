//! `check-variations`：可変の書体の照らし（M5 の単位 V）。書体ごとに、軸の端・間・名前つきの実体で、座標・輪郭・送り・高さを、sumie と
//! skrifa の両方で読んで比べる。
//!
//! `check-variations [--fonts system|<dir>] [--list <道の一覧>] [--filter <ファイル名の一部>] [--jobs N] [--glyphs N] [--out <file>]`
//!
//! - skrifa（resvg の下の依存と同じ版）は、出力だけを使い、コードは読まない。軸の値は全部 `font-variation-settings` で渡す（CSS の値からの
//!   写しは、Chrome の答えと照らした単体の試験が見る）。
//! - 座標と送りは同じ数、輪郭は点ごとに [`NEAR`] の内で同じことを見る。輪郭は、仕様から別に書いた読み（testkit の `naive_var`）とは
//!   ビットまで同じことを見る。
//! - 高さは、書体と軸の値の組ごとに 1 度：4 つとも別に書いた読みと同じ数、x の高さと大文字の高さは skrifa の小数の答えと 0.5 の内で同じ
//!   ことを見る（上と下の高さは、読む表の選び方が skrifa と違うので、skrifa とは比べない）。
//! - 輪郭で受ける違いは 2 つだけ：複合の字形の左の余白の扱いの差（ADR-229 (3)）と、部品のずらしの差分と原点（仮の点の 1 つ目）の差分を
//!   skrifa が整数に丸めること。輪郭ごとにあるべきずれを、仮の点の動きも入れて計算し、そのとおりのときだけ受ける。丸めだけでは出ない
//!   1 単位を超えるずれは、字形の数と最大を出し、`--out` にも書く。
//! - 送りで受ける違いも 2 つだけ：skrifa は負の送りを 0 で止めず、`HVAR` のない書体では USE_MY_METRICS の部品の差分を使う（Chrome は
//!   使わない）。別に書いた読みで両方の答えを計算し、そのとおりのときだけ受ける。
//! - 半分のきわの丸めの分かれ目は別に数える：skrifa が整数に丸める差分が半分から [`TIE`] の内にあって、1 単位（輪郭は、外の部品の
//!   行列を通した分）だけ違うもの。ちょうど半分（[`HALF`]）は入れない。乱数の形では字形の数に見合う数までしか
//!   受けず、本物の書体では 1 つも受けない（手元の書体では 0 件。出たら、手で計算して見る）。
//!
//! `check-variations --random <数> [--seed <種の始め>] [--jobs N] [--out <file>]`：軸の表（`font_gen::var_mix`）の値を種つきの乱数で混ぜて
//! 作った書体を、軸の境の両側・`avar` の折れ点の両側・頂点の両側・乱数の値で同じように照らす。CSS の指定からの座標は、別に書いた読みと
//! 照らす。軸の表の値と、2 軸の掛け合わせがどれだけ出たかも出す。
//!
//! システムの書体から作った結果は手元（`local/`）だけに置き、リポジトリに入れない。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use skrifa::instance::{Location, Size};
use skrifa::outline::DrawSettings;
use skrifa::raw::TableProvider as _;
use skrifa::raw::tables::glyf::{Anchor, CompositeGlyphFlags, Glyph};
use skrifa::{FontRef, GlyphId, MetadataProvider as _, Tag};
use sumie::fuzzing::{Check, GlyphState, VarAsk, VarGlyph, font_variations};
use sumie::{FontKey, FontSource};
use sumie_testkit::font_gen::naive::{Answer, varied};
use sumie_testkit::font_gen::naive_var::{Ask, Counts, Style, VarFace};
use sumie_testkit::font_gen::var_mix::{Mixed, PLACE, TABLE, excluded, mixed};
use sumie_testkit::jsonl::Line;

use crate::check_outlines::{Builder, Contour, Point, from_sumie};
use crate::inject::face_count;
use crate::oracle::{SYSTEM_FONT_DIRS, font_files};

/// 輪郭の点の差の上限（書体の単位）。skrifa は 26.6 の画素に丸めるので、16 倍で描かせても 1/1024 単位の丸めが残り、組ごとの丸めも
/// 積もる（手元の書体の最大は、組の多い Roboto Flex の 0.020。同じ点は、fontTools の小数の答えとは 0.0005 までで合う）。
const NEAR: f64 = 0.03;
/// [`NEAR`] の、乱数の形での値：入れ子の部品の行列が、丸めの残りを 2 倍ほどまで広げる（20 万字形で見た最大は 0.04 の内）。
const NEAR_MIXED: f64 = 0.06;

/// 丸めの分かれ目とみる、差分の半分からの近さ（単位）。重みは 16.16 なので、差分 900 で 0.014 までずれる。
const TIE: f64 = 0.02;

/// 差分がちょうど半分とみる近さ。向き（半分は大きい方へ）の誤りとみて、分かれ目としては受けない。まれに（送りの差分 33 万に 2 件）、本当は
/// ちょうど半分でも 16.16 の丸めで反対側に落ちるので、不合格になったら手で計算して見る。
const HALF: f64 = 1e-7;

/// 乱数の形で受ける分かれ目の数：この数の字形に 1 つと、あと [`FEW_TIES`]（乱数の形で見た割合は 5 万字形に 1 つほど。それより多ければ、丸めの順の差でなく、
/// 半分のきわだけの誤りを疑う）。
const GLYPHS_PER_TIE: usize = 25_000;
const FEW_TIES: usize = 2;

/// 差分 `v`（細かい計算の値）が、丸めの順で答えの分かれうる所か：半分のきわで、ちょうど半分ではない。
fn near_half(v: f64) -> bool {
    let far = (v - v.floor() - 0.5).abs();
    far > HALF && far <= TIE
}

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
    /// 送りが、計算したとおりに違う（負の送りを 0 で止めるのと、`HVAR` のない書体で USE_MY_METRICS の部品の差分を使わないの）
    AdvanceRule,
    /// 1 単位の差で、差分が [`TIE`] の内で半分のきわにある（重みの 16.16 の丸めの順が skrifa と違い、丸めが分かれる）
    Tie,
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
            Kind::AdvanceRule => "計算したとおりの送りの差（0 で止める・USE_MY_METRICS の部品の差分を使わない）",
            Kind::Tie => "半分のきわの丸めの分かれ目（1 単位。輪郭は、部品の行列を通した分）",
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
        matches!(self, Kind::Same | Kind::Shifted | Kind::AdvanceRule | Kind::Tie)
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

/// skrifa が仮の点を取る字形：複合の字形に USE_MY_METRICS の部品があれば、その部品（入れ子ならその中も）。
pub(crate) fn metrics_glyph(font: &FontRef<'_>, g: GlyphId) -> GlyphId {
    let (Ok(loca), Ok(glyf)) = (font.loca(None), font.glyf()) else { return g };
    let mut whole = g;
    for _ in 0..=1024 {
        let Some(Glyph::Composite(c)) = loca.get_glyf(whole, &glyf).ok().flatten() else { break };
        let own = c.components().filter(|p| p.flags.contains(CompositeGlyphFlags::USE_MY_METRICS)).last();
        let Some(own) = own else { break };
        whole = own.glyph.into();
    }
    whole
}

/// skrifa が整数に丸める動き：どの字形も原点の横、複合の字形はさらに部品のずらし。
fn rounded_moves(font: &FontRef<'_>, moves: &BTreeMap<usize, Vec<(f64, f64)>>) -> Vec<f64> {
    let (Ok(loca), Ok(glyf)) = (font.loca(None), font.glyf()) else { return Vec::new() };
    let mut out = Vec::new();
    for (g, m) in moves {
        let (own, phantom) = m.split_at(m.len() - 4);
        out.push(phantom[0].0);
        if matches!(loca.get_glyf(GlyphId::new(*g as u32), &glyf), Ok(Some(Glyph::Composite(_)))) {
            out.extend(own.iter().flat_map(|p| [p.0, p.1]));
        }
    }
    out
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
    let whole = metrics_glyph(font, g);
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
    /// 受けたずれ（[`Kind::Shifted`]）が 1 単位を超えた字形と、その最大
    shifted: BTreeMap<String, f64>,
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
        if !kind.explained() {
            let samples = self.samples.entry(kind).or_default();
            if samples.len() < 4 {
                samples.push(format!("{at}（{place}）{detail}"));
            }
        }
        // 分かれ目は、あとから 1 つずつ見られるように一覧に残す
        if !kind.explained() || kind == Kind::Tie {
            self.line(at, place, kind, detail);
        }
    }

    fn line(&mut self, at: &str, place: &str, kind: Kind, detail: String) {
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
        for (at, by) in other.shifted {
            let most = self.shifted.entry(at).or_default();
            *most = by.max(*most);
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
        self.errors.extend(other.errors);
    }

    /// `random`：乱数の形か（分かれ目を [`GLYPHS_PER_TIE`] 字形に 1 つと [`FEW_TIES`] まで受ける。本物の書体では受けない）。
    fn verdict(&self, random: bool) -> Result<(), String> {
        if self.glyphs == 0 {
            return Err("読んだ字形が 1 つもない（--fonts・--list・--filter を確かめる）".into());
        }
        let unexplained: usize = self.kinds.iter().filter(|(k, _)| !k.explained()).map(|(_, n)| n).sum();
        let ties = self.kinds.get(&Kind::Tie).copied().unwrap_or(0);
        match (unexplained, self.errors.len()) {
            (0, 0) if ties > if random { self.glyphs / GLYPHS_PER_TIE + FEW_TIES } else { 0 } => {
                Err(format!("丸めの分かれ目が多すぎる：字形 {} に {ties}（--out の一覧を見る）", self.glyphs))
            }
            (0, 0) => Ok(()),
            (n, e) => Err(format!("理由の分からない違い {n}・誤り {e}")),
        }
    }
}

/// 輪郭の差 `far` を、丸めの分かれ目とみるか：skrifa が整数に丸める動きが半分のきわ（`close`）にあって、1 単位だけ違う（外の部品の行列で
/// 広がる。乱数の形の行列は 1 段で 1.5 倍まで）。
fn outline_tie(far: Option<f64>, near: f64, close: &[f64]) -> bool {
    far.is_some_and(|d| d <= 1.5 + near) && !close.is_empty()
}

/// `glyf` の可変の書体 1 つを、軸の値の組 1 つで照らす。
fn check_place(name: &str, data: &Arc<Vec<u8>>, index: u32, place: &Place, most: u32, near: f64) -> Tally {
    let mut t = Tally { places: 1, ..Tally::default() };
    let face = format!("{name}#{index}");
    let Ok(font) = FontRef::from_index(data, index) else {
        t.errors.push(format!("{face}：skrifa が開けない"));
        return t;
    };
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
        substitute: ask.substitute,
        settings: &ask.settings,
    }];
    let read_again = naive.as_ref().map(|n| n.coords(&ask));
    if read_again.as_ref() != Some(&coords) {
        t.add(&face, &place.0, Kind::Coords, format!("{coords:?} と、読み直しの {read_again:?}"));
    }
    let mut first = true;
    let read = font_variations(&source, Some(index), &list, 0..glyphs.min(most), &sumie::Never, &mut |g: &VarGlyph<
        '_,
    >| {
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
            let spec = naive.as_ref().map(|n| n.heights(g.default_heights, &coords));
            if spec != Some(g.heights.map(i128::from)) {
                t.add(&at, &place.0, Kind::Heights, format!("{:?} と、読み直しの {spec:?}", g.heights));
            }
            // 書いていない高さに、skrifa は差分だけを足す。sumie は書いていないままにする
            let theirs = [(2, heights.x_height), (3, heights.cap_height)]
                .map(|(k, v)| of(v).filter(|_| g.default_heights[k] > 0));
            let exact = naive.as_ref().map_or([0.0; 4], |n| n.fine().exact_heights(&coords));
            for k in 0..2 {
                let (a, b) = (ours[k], theirs[k]);
                let tie = near_half(exact[k + 2]) && a.zip(b).is_some_and(|(a, b)| (a - b).abs() <= 1.0);
                if !same(a, b) {
                    t.add(&at, &place.0, if tie { Kind::Tie } else { Kind::Heights }, format!("{a:?} と {b:?}"));
                }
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
        // 点の動きの、細かい計算の値（分かれ目かを見るときだけ）
        let fine_moves = || {
            let (mut all, mut counts) = (BTreeMap::new(), Counts::default());
            let fine = naive.as_ref().filter(|_| moved).map(VarFace::fine);
            varied(data, index, o.glyph, &mut |g, points, contours| {
                let moves = fine.as_ref()?.moves(&mut counts, g, points, contours, &coords)?;
                all.insert(g, moves.clone());
                Some(moves)
            });
            all
        };
        let id = GlyphId::from(o.glyph);
        let mut pen = Builder::new(16.0);
        let theirs =
            outlines.get(id).is_some_and(|v| v.draw(DrawSettings::unhinted(size, &location), &mut pen).is_ok());
        // 分かれ目の中身（差と、半分のきわの動き）
        let mut detail = String::new();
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
                        Some((d, _)) if d <= near => {
                            larger(&mut t.deviation, d, || at.clone());
                            let most = shifts.iter().flatten().fold(0.0f64, |m, v| m.max(v.abs()));
                            if most > 1.0 {
                                t.shifted.insert(at.clone(), most);
                                t.line(&at, &place.0, Kind::Shifted, format!("{most:.3} 単位"));
                            }
                            if most <= NEAR { Kind::Same } else { Kind::Shifted }
                        }
                        far => {
                            let mut close = rounded_moves(&font, &fine_moves());
                            close.retain(|v| near_half(*v));
                            detail = format!("差 {far:?}・半分のきわの動き {close:?}");
                            if !outline_tie(far.map(|f| f.0), near, &close) {
                                return t.add(&at, &place.0, Kind::Outline, detail);
                            }
                            Kind::Tie
                        }
                    }
                }
            }
        };
        t.add(&at, &place.0, kind, detail);
        let (ours, theirs) = (g.advance.map(f64::from), metrics.advance_width(id).map(f64::from));
        if ours != theirs {
            // skrifa の送りが、0 で止めず、`HVAR` がなければ差分だけを USE_MY_METRICS の部品から取ったとおりか
            let of =
                |g: GlyphId, coords: &[i16]| naive.as_ref()?.signed_advance(u16::try_from(g.to_u32()).ok()?, coords);
            let from = if font.hvar().is_ok() { id } else { metrics_glyph(&font, id) };
            let moved = of(from, &coords).zip(of(from, &[])).map(|(v, base)| v - base);
            let expected = moved.zip(of(id, &[])).map(|(by, base)| (base + by) as f64);
            let own = ours == of(id, &coords).map(|v| v.max(0) as f64);
            let exact =
                naive.as_ref().and_then(|n| n.fine().exact_advance(u16::try_from(from.to_u32()).ok()?, &coords));
            let tie = exact.is_some_and(near_half);
            let kind = match (theirs, expected) {
                _ if !own => Kind::Advance,
                (a, b) if a == b => Kind::AdvanceRule,
                (Some(a), Some(b)) if tie && (a - b).abs() == 1.0 => Kind::Tie,
                _ => Kind::Advance,
            };
            t.add(&at, &place.0, kind, format!("{ours:?} と {theirs:?}"));
        }
    });
    t.glyphs = read.glyphs;
    if let Check::Violation(what) = read.check {
        t.errors.push(format!("{face}（{}）：{what}", place.0));
    } else if read.glyphs != glyphs.min(most) as usize {
        t.errors.push(format!(
            "{face}（{}）：字形 {} のうち、sumie が読んだのは {}",
            place.0,
            glyphs.min(most),
            read.glyphs
        ));
    }
    t
}

/// CSS の指定からの座標を、別に書いた読みと照らす。
fn check_css(name: &str, data: &Arc<Vec<u8>>, ask: &Ask) -> Tally {
    let mut t = Tally::default();
    let source = FontSource { key: FontKey([0; 32]), data: data.clone() };
    let coords = VarFace::open(data, 0).map_or(Vec::new(), |f| f.coords(ask));
    let want: &[i16] = if coords.iter().any(|c| *c != 0) { &coords } else { &[] };
    let list = [VarAsk {
        weight: ask.weight,
        stretch: ask.stretch,
        style: match ask.style {
            Style::Normal => (0, 0.0),
            Style::Italic => (1, 0.0),
            Style::Oblique(a) => (2, a),
        },
        size: ask.size,
        optical: ask.optical,
        substitute: ask.substitute,
        settings: &ask.settings,
    }];
    let read = font_variations(&source, Some(0), &list, 0..1, &sumie::Never, &mut |g: &VarGlyph<'_>| {
        if g.coords != want {
            t.add(name, "CSS", Kind::Coords, format!("{ask:?}：{:?} と {want:?}", g.coords));
        }
    });
    if read.glyphs != 1 || read.check != Check::Ok {
        t.errors.push(format!("{name}（{ask:?}）：{:?}", read.check));
    }
    t
}

/// 軸の表の、値ごとの数と、2 軸の掛け合わせごとの数。
#[derive(Debug, Default)]
struct Spread {
    values: BTreeMap<&'static str, BTreeMap<&'static str, usize>>,
    pairs: BTreeMap<[(&'static str, &'static str); 2], usize>,
}

impl Spread {
    fn add(&mut self, m: &Mixed) {
        for place in &m.places {
            let mut all = m.traits.clone();
            all.push((PLACE, place.0));
            all.sort_unstable();
            for (k, a) in all.iter().enumerate() {
                *self.values.entry(a.0).or_default().entry(a.1).or_default() += 1;
                for b in &all[k + 1..] {
                    *self.pairs.entry([*a, *b]).or_default() += 1;
                }
            }
        }
    }

    /// 軸の表の全部の値の、2 軸の掛け合わせのうち、1 度も出なかったもの（一緒に出ようのないものは除く）。
    fn missing(&self) -> Vec<String> {
        let mut all: Vec<_> = TABLE.iter().flat_map(|(a, v)| v.iter().map(move |v| (*a, *v))).collect();
        all.sort_unstable();
        let mut out = Vec::new();
        for (k, a) in all.iter().enumerate() {
            for b in all[k + 1..].iter().filter(|b| b.0 != a.0 && !excluded(*a, **b)) {
                if !self.pairs.contains_key(&[*a, *b]) {
                    out.push(format!("{}={} × {}={}", a.0, a.1, b.0, b.1));
                }
            }
        }
        out
    }
}

/// 乱数の形 `count` 個を、種 `seed` から順に照らす。
fn random(seed: u64, count: u64, jobs: usize) -> (Tally, Spread) {
    let (next, results) = (AtomicU64::new(0), Mutex::new(Vec::new()));
    std::thread::scope(|s| {
        for _ in 0..jobs {
            s.spawn(|| {
                while let Some(k) = Some(next.fetch_add(1, Ordering::Relaxed)).filter(|k| *k < count) {
                    let m = mixed(seed + k);
                    let (name, data) = (format!("種 {}", seed + k), Arc::new(m.data.clone()));
                    let mut t = Tally { faces: 1, ..Tally::default() };
                    for (what, values) in &m.places {
                        t.join(check_place(&name, &data, 0, &((*what).into(), values.clone()), 65_536, NEAR_MIXED));
                    }
                    for ask in &m.css {
                        t.join(check_css(&name, &data, ask));
                    }
                    // 余白と行列をわざと大きくした形なので、大きなずれは数えない
                    t.shifted.clear();
                    t.lines.retain(|l| !l.contains(Kind::Shifted.name()));
                    results.lock().unwrap_or_else(|e| e.into_inner()).push((k, t, m));
                }
            });
        }
    });
    let mut results = results.into_inner().unwrap_or_else(|e| e.into_inner());
    results.sort_by_key(|r| r.0);
    let (mut t, mut spread) = (Tally::default(), Spread::default());
    for (_, one, m) in results {
        t.join(one);
        spread.add(&m);
    }
    (t, spread)
}

pub fn run(args: &[String]) -> Result<(), String> {
    use crate::corpus::{arg, check_args, num_arg};
    if arg(args, "--random").is_some() {
        check_args(args, &["--random", "--seed", "--jobs", "--out"], &[], 0)?;
        let count = num_arg::<u64>(args, "--random", 0)?;
        let (t, spread) = random(num_arg(args, "--seed", 0)?, count, num_arg::<usize>(args, "--jobs", 4)?.max(1));
        for (axis, values) in &spread.values {
            let values: Vec<_> = values.iter().map(|(v, n)| format!("{v} {n}")).collect();
            println!("{axis}：{}", values.join("・"));
        }
        let missing = spread.missing();
        let least = spread.pairs.values().min().copied().unwrap_or(0);
        println!(
            "2 軸の掛け合わせ {}（いちばん少ないもの {least} 組）・出なかったもの {}",
            spread.pairs.len(),
            missing.len()
        );
        report(&t, arg(args, "--out"))?;
        return match missing.first() {
            Some(first) => Err(format!("出なかった掛け合わせ {}（{first} など。--random を増やす）", missing.len())),
            None => t.verdict(true),
        };
    }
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
    let (jobs, mut faces, mut closed) = (num_arg::<usize>(args, "--jobs", 4)?.max(1), 0usize, 0usize);
    // 可変だが、輪郭が `glyf` でない書体（CFF2・`hvgl` など）
    let mut others = Vec::new();
    // 仕事は（書体, 軸の値の組）ごとに分ける
    let mut work = Vec::new();
    for path in &files {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let data = Arc::new(std::fs::read(path).map_err(|e| format!("{name}：{e}"))?);
        for index in 0..face_count(&data) {
            let Ok(font) = FontRef::from_index(&data, index) else {
                closed += 1;
                continue;
            };
            if font.fvar().is_err() {
                continue;
            }
            if font.glyf().is_err() {
                others.push(format!("{name}#{index}"));
                continue;
            }
            faces += 1;
            work.extend(places(&font).into_iter().map(|p| (name.clone(), data.clone(), index, p)));
        }
    }
    println!("skrifa が開けない書体 {closed}（照らさない）");
    println!("可変だが glyf のない書体 {}（照らさない）：{}", others.len(), others.join("・"));
    let (next, results) = (AtomicUsize::new(0), Mutex::new(Vec::new()));
    std::thread::scope(|s| {
        for _ in 0..jobs {
            s.spawn(|| {
                while let Some((k, (name, data, index, place))) =
                    Some(next.fetch_add(1, Ordering::Relaxed)).and_then(|k| Some((k, work.get(k)?)))
                {
                    let t = check_place(name, data, *index, place, most, NEAR);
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
    report(&t, arg(args, "--out"))?;
    t.verdict(false)
}

/// 数と例を出し、`out` に違いの一覧を書く。
fn report(t: &Tally, out: Option<&str>) -> Result<(), String> {
    for e in &t.errors {
        println!("誤り：{e}");
    }
    println!("可変の glyf の書体 {}・軸の値の組 {}・字形 {}", t.faces, t.places, t.glyphs);
    println!(
        "1 字形の最大：手間 {}（{}）・組 {}（{}）・差分 {}（{}）",
        t.work.0, t.work.1, t.tuples.0, t.tuples.1, t.deltas.0, t.deltas.1
    );
    println!("同じとした輪郭の、点の差の最大 {:.5} 単位（{}）", t.deviation.0, t.deviation.1);
    let far = t.shifted.iter().max_by(|a, b| a.1.total_cmp(b.1));
    if let Some((at, most)) = far {
        println!("1 単位を超えてずれる字形 {}（最大 {most:.3} 単位、{at}）", t.shifted.len());
    }
    for (kind, n) in &t.kinds {
        let samples = t.samples.get(kind).map_or(String::new(), |s| format!("：{}", s.join("・")));
        println!("{n:>9} {}{samples}", kind.name());
    }
    if let Some(out) = out {
        let mut text = t.lines.join("\n");
        if !text.is_empty() {
            text.push('\n');
        }
        std::fs::write(out, text).map_err(|e| format!("{out}：{e}"))?;
    }
    Ok(())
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
            t.join(check_place(name, &data, 0, &place, 5, NEAR));
        }
        t
    }

    /// 組み立てた書体が skrifa と合う：原点が動く単純な字形と複合の字形も、計算したずれのとおり。見ない字形は、点どうしの合わせ（5。
    /// ずれを計算しない）・ずらしに行列を掛ける部品（6。skrifa は列の長さを掛ける）・点のない輪郭（7。skrifa は読まない）。
    #[test]
    fn built_fonts_match_skrifa() {
        for name in ["plain", "phantom", "map-1"] {
            let t = seed(name);
            assert_eq!(t.verdict(false), Ok(()), "{name}：{:?}", t.samples);
            let n = |k| t.kinds.get(&k).copied().unwrap_or(0);
            assert!(n(Kind::Same) >= 40 && n(Kind::Shifted) >= 4, "{name}：{:?}", t.kinds);
        }
    }

    /// 乱数の形も skrifa と合い、軸の表の 2 軸の掛け合わせが全部出る。種が同じなら同じ形。
    #[test]
    fn mixed_fonts_match_skrifa() {
        let (t, spread) = random(0, 200, 2);
        assert_eq!(t.verdict(true), Ok(()), "{:?}", t.samples);
        // 頂点のほとんどは、座標の動ける側にある
        let [stuck, able] = (0..200).map(|s| mixed(s).peaks).fold([0; 2], |a, p| [a[0] + p[0], a[1] + p[1]]);
        assert!(stuck > 0 && able > 10 * stuck, "{stuck} と {able}");
        assert_eq!(spread.missing(), Vec::<String>::new());
        let n = |k| t.kinds.get(&k).copied().unwrap_or(0);
        assert!(n(Kind::Same) > 5_000 && n(Kind::Shifted) > 1_000 && n(Kind::AdvanceRule) > 20, "{:?}", t.kinds);
        assert_eq!(n(Kind::BothBroken), 0);
        assert!(mixed(7).data == mixed(7).data && mixed(7).data != mixed(8).data);
    }

    /// 細かい計算の読みは、16.16 の丸めで半分から外れる差分も、ちょうど半分と見る：重み 2048/16384 × 3/16384 = 1.5/65536 と、差分 65,536。
    #[test]
    fn the_fine_reading_sees_exact_halves() {
        use sumie_testkit::font_gen::{FontBuilder, VarData, fvar, hvar, var_store};
        const D: i16 = 1 << 14;
        let data = VarData { regions: vec![0], words: 1, long: true, rows: vec![vec![65_536]] };
        let axes = [(*b"wght", [0, 0, 1 << 16]), (*b"wdth", [0, 0, 1 << 16])];
        let f = FontBuilder::new(1000, &[(500, 0)])
            .table(b"fvar", fvar(&axes, &[]))
            .table(b"HVAR", hvar(&var_store(2, &[vec![[0, D, D]; 2]], &[data])))
            .build();
        let n = VarFace::open(&f, 0).expect("可変の書体");
        assert_eq!([n.exact_advance(0, &[2048, 3]), n.fine().exact_advance(0, &[2048, 3])], [Some(2.0), Some(1.5)]);
    }

    /// 軸の表の値が 1 つも出なければ、その値の掛け合わせが全部「出なかったもの」になる。一緒に出ようのないものは数えない。
    #[test]
    fn missing_values_are_found() {
        let of = |keep: &dyn Fn(&str, &str) -> bool| {
            let mut s = Spread::default();
            let all: Vec<_> = TABLE.iter().flat_map(|(a, v)| v.iter().map(move |v| (*a, *v))).collect();
            for (k, a) in all.iter().enumerate() {
                for b in all[k + 1..].iter().filter(|b| b.0 != a.0 && keep(a.0, a.1) && keep(b.0, b.1)) {
                    let mut pair = [*a, *b];
                    pair.sort_unstable();
                    s.pairs.insert(pair, 1);
                }
            }
            s.missing()
        };
        assert_eq!(of(&|_, _| true), Vec::<String>::new());
        let missing = of(&|axis, v| (axis, v) != ("HVAR", "短い写し"));
        assert!(missing.len() > 30 && missing.iter().all(|m| m.contains("HVAR=短い写し")), "{missing:?}");
        let missing = of(&|axis, v| (axis, v) != (PLACE, "折れ点の両側"));
        assert!(!missing.iter().any(|m| m.contains("avar=ない")) && missing.iter().any(|m| m.contains("avar=曲げる")));
        // 組む側も、表の値を全部出す（1 度も出ない値があれば、`mixed_fonts_match_skrifa` が落ちる）
        assert!(!Spread::default().missing().is_empty());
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
        assert_eq!([22.5028, -37.4995, 22.53, 0.0].map(near_half), [true, true, false, false]);
        // ちょうど半分は、分かれ目でない（向きの誤り）
        assert_eq!([22.5, -37.5, 0.5 + 1e-9].map(near_half), [false; 3]);
    }

    /// 理由の分からない違いが 1 つでもあれば、また 1 つも読まなければ誤り。
    #[test]
    fn verdict_fails_on_unexplained() {
        assert!(Tally::default().verdict(true).is_err());
        let mut t = Tally { glyphs: 1, ..Tally::default() };
        t.add("a", "b", Kind::Shifted, String::new());
        assert_eq!((t.verdict(false), t.lines.len()), (Ok(()), 0));
        t.add("a", "b", Kind::Advance, String::new());
        assert!(t.verdict(true).is_err() && t.lines.len() == 1);
        // 分かれ目は、乱数の形の、字形の数に見合う数までだけ受け、一覧に書く
        let ties = |glyphs: usize, n: usize, random: bool| {
            let mut t = Tally { glyphs, ..Tally::default() };
            (0..n).for_each(|_| t.add("a", "b", Kind::Tie, String::new()));
            (t.verdict(random).is_ok(), t.lines.len())
        };
        assert_eq!(
            [ties(1, 2, true), ties(1, 3, true), ties(50_000, 4, true), ties(50_000, 5, true), ties(50_000, 1, false)],
            [(true, 2), (false, 3), (true, 4), (false, 5), (false, 1)]
        );
        // 輪郭の分かれ目は、半分のきわの動きがあって、1.5 単位の内のものだけ
        let tie = |d, close: &[f64]| outline_tie(d, 0.05, close);
        assert_eq!(
            [tie(Some(1.5), &[2.49]), tie(Some(1.6), &[2.49]), tie(Some(1.0), &[]), tie(None, &[2.49])],
            [true, false, false, false]
        );
        // 受けたずれの大きさは、字形ごとの最大を残す
        let of = |by: f64| Tally { shifted: BTreeMap::from([("a".into(), by)]), ..Tally::default() };
        [2.0, 5.5, 3.0].map(of).into_iter().for_each(|o| t.join(o));
        assert_eq!(t.shifted.into_values().collect::<Vec<_>>(), [5.5]);
    }
}
