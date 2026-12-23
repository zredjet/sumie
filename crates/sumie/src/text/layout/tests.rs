//! 字の位置の試験：手で書いた組み結果と、手で求めた答え。段 × 字の素朴な求め方との乱数の突き合わせは `tests/mutate_layout.rs`。
#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing
)]

use super::*;
use crate::budget::CANCEL_INTERVAL;
use crate::cancel::Never;
use crate::error::Stage;
use crate::font::{CoordsNo, FaceNo, GlyphId};
use crate::text::buffer::GlyphPos;
use crate::text::input::{AdjustMetric, CapsVariant, Kerning, Posture, SpacingTrim, TextChar, TextInput, TextStyle};

const NONE: TextRange = TextRange { from: 0, to: 0 };

/// 大きさ 10・書体の単位 1000 の、素の値の組。送り 500 の字は 5 進む。
const PLAIN: TextStyle = TextStyle {
    names: NONE,
    name_ends: NONE,
    lang: NONE,
    axes: NONE,
    features: NONE,
    weight: 400.0,
    stretch: 100.0,
    angle: 0.0,
    size: 10.0,
    letter_spacing: 0.0,
    word_spacing: 0.0,
    adjust: 0.0,
    variants: 0,
    posture: Posture::Normal,
    kerning: Kerning::Auto,
    caps: CapsVariant::Normal,
    rendering: TextRendering::Auto,
    trim: SpacingTrim::Normal,
    adjust_metric: AdjustMetric::None,
    adjust_from_font: false,
    optical: true,
    synth_weight: true,
    synth_style: true,
    synth_caps: true,
    pad: 0,
};

/// 要素に書いたもの（`x`・`y`・`dx`・`dy`・`rotate` の順）。
#[derive(Clone, Copy)]
struct At {
    from: u32,
    to: u32,
    lists: [&'static [f64]; 5],
    length: f64,
    fit: LengthFit,
    anchor: ChunkAnchor,
}

fn at_chars(from: u32, to: u32) -> At {
    At { from, to, lists: [&[]; 5], length: 0.0, fit: LengthFit::Spacing, anchor: ChunkAnchor::Start }
}

impl At {
    fn list(mut self, i: usize, v: &'static [f64]) -> At {
        self.lists[i] = v;
        self
    }
    fn x(self, v: &'static [f64]) -> At {
        self.list(0, v)
    }
    fn y(self, v: &'static [f64]) -> At {
        self.list(1, v)
    }
    fn dx(self, v: &'static [f64]) -> At {
        self.list(2, v)
    }
    fn dy(self, v: &'static [f64]) -> At {
        self.list(3, v)
    }
    fn rotate(self, v: &'static [f64]) -> At {
        self.list(4, v)
    }
    fn length(self, length: f64, fit: LengthFit) -> At {
        At { length, fit, ..self }
    }
    fn anchor(self, anchor: ChunkAnchor) -> At {
        At { anchor, ..self }
    }
}

/// 組み結果の字形：まとまりの始めの字・送り・ずれ。
type Glyphs = Vec<(u32, i32, [i32; 2])>;

struct Case {
    text: &'static str,
    spans: Vec<At>,
    nodes: Vec<u32>,
    styles: Vec<TextStyle>,
    /// 区切り：終わりの次の字・値の組・印
    runs: Vec<(u32, u32, u32)>,
    /// なければ 1 字 1 字形・送り 500
    glyphs: Option<Glyphs>,
    scale: f64,
}

impl Case {
    fn new(text: &'static str, spans: &[At]) -> Case {
        let n = text.chars().count() as u32;
        Case {
            text,
            spans: spans.to_vec(),
            nodes: vec![0],
            styles: vec![PLAIN],
            runs: vec![(n, 0, 0)],
            glyphs: None,
            scale: 1.0,
        }
    }
    fn glyphs(mut self, g: &[(u32, i32, [i32; 2])]) -> Case {
        self.glyphs = Some(g.to_vec());
        self
    }
    fn style(mut self, f: impl Fn(&mut TextStyle)) -> Case {
        f(&mut self.styles[0]);
        self
    }
}

/// 答え（試験で比べやすい形）。
#[derive(Debug)]
struct Laid {
    placed: Vec<bool>,
    runs: Vec<RunLook>,
    pieces: Vec<TextPiece>,
    glyphs: Vec<PlacedGlyph>,
    cells: Vec<PlacedCell>,
    work: u64,
}

impl Laid {
    /// かけらの始めの字と、頭の位置。
    fn heads(&self) -> Vec<(u32, f64, f64)> {
        self.pieces.iter().map(|p| (p.chars.from, p.x, p.y)).collect()
    }
    fn starts(&self) -> Vec<u32> {
        self.pieces.iter().map(|p| p.chars.from).collect()
    }
}

fn lay(c: &Case) -> Laid {
    let mut numbers: Vec<f64> = Vec::new();
    let mut put = |v: &[f64]| {
        let from = numbers.len() as u32;
        numbers.extend_from_slice(v);
        TextRange { from, to: numbers.len() as u32 }
    };
    let spans: Vec<PlaceSpan> = c
        .spans
        .iter()
        .map(|s| {
            let [x, y, dx, dy, rotate] = s.lists.map(&mut put);
            PlaceSpan {
                chars: TextRange { from: s.from, to: s.to },
                x,
                y,
                dx,
                dy,
                rotate,
                length: s.length,
                fit: s.fit,
                anchor: s.anchor,
                pad: [0; 6],
            }
        })
        .collect();
    let mut chars: Vec<TextChar> =
        c.text.chars().map(|c| TextChar { c, style: 0, placed: false, pad: [0; 3] }).collect();
    let budget = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let place = PlaceInput { spans: &spans, numbers: &numbers, nodes: &c.nodes, scale: c.scale };
    let places = assign_places(&budget, &place, &c.styles, &mut chars).unwrap();
    let est = places_bound(chars.len() as u64, spans.len() as u64, numbers.len() as u64, c.nodes.len() as u64);
    assert!(budget.work() <= est.0 && budget.peak() <= est.1, "{} {est:?}", budget.work());
    let plain: Glyphs = (0..chars.len() as u32).map(|i| (i, 500, [0, 0])).collect();
    let all = c.glyphs.as_ref().unwrap_or(&plain);
    let mut shaped = ShapedText { runs: MVec::new(&budget), glyphs: MVec::new(&budget) };
    let (mut from, mut g) = (0u32, 0u32);
    for &(to, style, run_marks) in &c.runs {
        let first = g;
        while let Some(&(cluster, x_advance, [x_offset, y_offset])) = all.get(g as usize).filter(|x| x.0 < to) {
            let pos = GlyphPos { x_advance, y_advance: 0, x_offset, y_offset };
            shaped.glyphs.push(RunGlyph { id: GlyphId(1), flags: 0, cluster, source: cluster, pos }).unwrap();
            g += 1;
        }
        shaped
            .runs
            .push(ShapedRun {
                chars: TextRange { from, to },
                glyphs: TextRange { from: first, to: g },
                face: FaceNo(0),
                coords: CoordsNo(0),
                style,
                marks: run_marks,
                em: 1000,
                pad: 0,
                scale: if run_marks & marks::SMALL == 0 { 1.0 } else { 0.7 },
                track: 0.0,
            })
            .unwrap();
        from = to;
    }
    let input = TextInput {
        chars: &chars,
        styles: &c.styles,
        names: &[],
        name_ends: &[],
        langs: &[],
        axes: &[],
        features: &[],
    };
    let (work, bytes) = (budget.work(), budget.bytes());
    let out = arrange_text(&budget, &input, &shaped, &place, places.as_slice()).unwrap();
    let fitted = spans.iter().filter(|s| s.length > 0.0);
    let est = arrange_bound(ArrangeSize {
        chars: chars.len() as u64,
        glyphs: shaped.glyphs.len() as u64,
        runs: shaped.runs.len() as u64,
        spans: spans.len() as u64,
        fitted: fitted.clone().count() as u64,
        levels: fitted.filter(|s| s.fit == LengthFit::SpacingAndGlyphs).count() as u64,
    });
    assert!(budget.work() - work <= est.0 && budget.peak() <= bytes + est.1, "{} {est:?}", budget.work() - work);
    assert!(budget.max_spend() < CANCEL_INTERVAL);
    Laid {
        placed: chars.iter().map(|c| c.placed).collect(),
        runs: out.runs.as_slice().to_vec(),
        pieces: out.pieces.as_slice().to_vec(),
        glyphs: out.glyphs.as_slice().to_vec(),
        cells: out.cells.as_slice().to_vec(),
        work: budget.work(),
    }
}

#[track_caller]
fn assert_heads(l: &Laid, want: &[(u32, f64, f64)]) {
    let got = l.heads();
    let near = got.len() == want.len()
        && got.iter().zip(want).all(|(a, b)| a.0 == b.0 && (a.1 - b.1).abs() < 1e-9 && (a.2 - b.2).abs() < 1e-9);
    assert!(near, "\n求めた {got:?}\n答え   {want:?}");
}

/// 内側の並びが勝ち、足りない分は外側の並びの同じ字の値。`rotate` は終わりの値が続く。
#[test]
fn inner_lists_win_and_the_last_rotation_goes_on() {
    let l = lay(&Case::new(
        "abcdef",
        &[
            at_chars(0, 6).x(&[0.0, 100.0, 200.0, 300.0]).rotate(&[10.0, 20.0]),
            at_chars(1, 4).x(&[50.0]).rotate(&[90.0]),
        ],
    ));
    assert_heads(
        &l,
        &[(0, 0.0, 0.0), (1, 50.0, 0.0), (2, 200.0, 0.0), (3, 300.0, 0.0), (4, 305.0, 0.0), (5, 310.0, 0.0)],
    );
    assert_eq!(l.pieces.iter().map(|p| p.rotate).collect::<Vec<_>>(), [10.0, 90.0, 90.0, 90.0, 20.0, 20.0]);
    assert_eq!(l.placed, [true, true, true, true, false, false]);
}

/// 結合の記号に書いた `x`・`rotate` は読み飛ばし（合字をほどく印も立てない）、`dx`・`dy` は次の字に足す。
#[test]
fn marks_pass_their_shifts_on() {
    let c = Case::new(
        "a\u{301}bc",
        &[at_chars(0, 4).x(&[10.0, 77.0]).dx(&[1.0, 2.0, 4.0]).dy(&[0.0, 8.0]).rotate(&[0.0, 45.0, 0.0])],
    )
    .glyphs(&[(0, 500, [0, 0]), (0, 0, [-30, 20]), (2, 500, [0, 0]), (3, 500, [0, 0])]);
    let l = lay(&c);
    assert_heads(&l, &[(0, 11.0, 0.0), (2, 22.0, 8.0), (3, 27.0, 8.0)]);
    assert_eq!(l.placed, [true, false, false, false]);
    assert!(l.pieces.iter().all(|p| p.rotate == 0.0));
    // 記号の字形は、基の字と同じまとまりで、組版のずれのまま
    assert!((l.glyphs[1].x - (11.0 + 5.0 - 0.3)).abs() < 1e-9 && (l.glyphs[1].y + 0.2).abs() < 1e-9);
}

/// 節の境をまたいだまとまり（倍率 1）：字形は前の部分に置き、残りの字から新しいかけらが始まる。次のまとまりはそのかけらに続き、書いた
/// `rotate` は効かず、`dx` はさらに次の字へ。
#[test]
fn a_cluster_across_nodes_starts_an_empty_piece() {
    let joined: &[(u32, i32, [i32; 2])] =
        &[(0, 500, [0, 0]), (1, 500, [0, 0]), (1, 0, [0, 0]), (3, 500, [0, 0]), (4, 500, [0, 0])];
    let mut c = Case::new("ab\u{301}cd", &[at_chars(0, 5), at_chars(2, 5).dx(&[3.0, 4.0]).rotate(&[9.0, 30.0, 0.0])])
        .glyphs(joined);
    c.nodes = vec![0, 2];
    let l = lay(&c);
    // 記号は `dx`・`rotate` を受けない。c の `dx` と合わせて d へ
    assert_heads(&l, &[(0, 0.0, 0.0), (2, 10.0, 0.0), (4, 22.0, 0.0)]);
    assert_eq!(
        l.pieces.iter().map(|p| (p.glyphs.from, p.glyphs.to, p.rotate)).collect::<Vec<_>>(),
        [(0, 3, 0.0), (3, 4, 0.0), (4, 5, 0.0)]
    );
    assert_eq!(l.placed, [true, false, false, false, false]);
    // d が x を書けば、c の `dx` は消え、`dy` は残る
    c.spans[1] = at_chars(2, 5).dx(&[3.0, 4.0, 1.0]).dy(&[0.0, 6.0]);
    c.spans.push(at_chars(4, 5).x(&[50.0]));
    assert_heads(&lay(&c), &[(0, 0.0, 0.0), (2, 10.0, 0.0), (4, 51.0, 6.0)]);
    // y を書けば、c の `dy` は消え、`dx` は残る
    c.spans[2] = at_chars(4, 5).y(&[50.0]);
    assert_heads(&lay(&c), &[(0, 0.0, 0.0), (2, 10.0, 0.0), (4, 23.0, 50.0)]);
    c.spans.truncate(2);
    // `textLength` の端には、c の見えない位置（自分のずれを足した所）も入る
    c.spans[1] = at_chars(2, 5).dx(&[0.0, -5.0]).length(30.0, LengthFit::SpacingAndGlyphs);
    assert_heads(&lay(&c), &[(0, 0.0, 0.0), (2, 20.0, 0.0), (4, 20.0, 0.0)]);
    // x を書けば、かけらは分かれる
    c.spans[1] = at_chars(2, 5).x(&[0.0, 50.0]);
    assert_heads(&lay(&c), &[(0, 0.0, 0.0), (2, 10.0, 0.0), (3, 50.0, 0.0)]);
    // 合字の残り（ふつうの字）は、自分の `dx`・`rotate` を受ける。字の間は、まとまりに 1 度だけ
    let mut c = Case::new("fixy", &[at_chars(0, 4), at_chars(1, 4).dx(&[20.0, 5.0, 7.0]).rotate(&[40.0, 10.0, 20.0])])
        .glyphs(&[(0, 900, [0, 0]), (2, 500, [0, 0]), (3, 500, [0, 0])])
        .style(|s| s.letter_spacing = 1.0);
    c.nodes = vec![0, 1];
    let l = lay(&c);
    assert_heads(&l, &[(0, 0.0, 0.0), (1, 30.0, 0.0), (3, 48.0, 0.0)]);
    assert_eq!(l.pieces.iter().map(|p| p.rotate).collect::<Vec<_>>(), [0.0, 40.0, 20.0]);
}

/// 倍率が 1 でなければ、節の頭で組みを切る印が立つ（記号でも）。`geometricPrecision` と、倍率 1 の回転では立たない。
#[test]
fn nodes_break_shaping_when_scaled() {
    let placed = |scale: f64, precise: bool| {
        let mut c = Case::new("ab\u{301}cd", &[at_chars(0, 5)]);
        (c.nodes, c.scale) = (vec![0, 2, 4], scale);
        if precise {
            c.styles[0].rendering = TextRendering::GeometricPrecision;
        }
        lay(&c).placed
    };
    assert_eq!(placed(2.0, false), [true, false, true, false, true]);
    let turned = text_scale([0.8, 0.6, -0.6, 0.8]);
    for (scale, precise) in [(1.0, false), (2.0, true), (turned, false), (f64::NAN, false)] {
        assert_eq!(placed(scale, precise), [true, false, false, false, false], "{scale}");
    }
    assert!(placed(1.00001, false)[4]);
}

/// 合字の途中の字に書いた `dx`・`dy` は合字の次の字へ。`rotate` は合字の頭の値だけ。
#[test]
fn a_ligature_passes_inner_shifts_on() {
    let c = Case::new(
        "affib",
        &[at_chars(0, 5).dx(&[0.0, 0.0, 2.0, 4.0, 8.0]).dy(&[0.0, 0.0, 1.0]).rotate(&[0.0, 90.0, 5.0, 6.0, 0.0])],
    )
    .glyphs(&[(0, 500, [0, 0]), (1, 900, [0, 0]), (4, 500, [0, 0])]);
    let l = lay(&c);
    assert_heads(&l, &[(0, 0.0, 0.0), (1, 5.0, 0.0), (4, 5.0 + 9.0 + 14.0, 1.0)]);
    assert_eq!(l.pieces.iter().map(|p| p.rotate).collect::<Vec<_>>(), [0.0, 90.0, 0.0]);
    assert_eq!(l.cells.iter().map(|c| (c.chars.from, c.chars.to)).collect::<Vec<_>>(), [(0, 1), (1, 4), (4, 5)]);
}

/// 合字の途中に `x` があれば、組版がほどけるように `placed` が立ち、ほどいた形なら書いた位置に来る。
#[test]
fn x_inside_a_ligature_splits_it() {
    let l = lay(&Case::new("ffi", &[at_chars(0, 3).x(&[0.0, 40.0])]));
    assert_eq!(l.placed, [true, true, false]);
    assert_heads(&l, &[(0, 0.0, 0.0), (1, 40.0, 0.0)]);
}

/// まとまりの字形は、位置と回転を一緒に受ける：記号のずれも一緒に回る。
#[test]
fn a_cluster_turns_as_one() {
    let c = Case::new("a\u{301}", &[at_chars(0, 2).x(&[100.0]).y(&[50.0]).rotate(&[90.0])])
        .glyphs(&[(0, 500, [0, 0]), (0, 0, [-100, 200])]);
    let l = lay(&c);
    // 右へ 4・上へ 2 のずれは、90 度（時計回り）で、右へ 2・下へ 4
    assert!((l.glyphs[0].x - 100.0).abs() < 1e-9 && (l.glyphs[0].y - 50.0).abs() < 1e-9);
    assert!((l.glyphs[1].x - 102.0).abs() < 1e-9 && (l.glyphs[1].y - 54.0).abs() < 1e-9);
    let m = l.pieces[0].linear(10.0);
    assert!((m[0]).abs() < 1e-9 && (m[1] - 10.0).abs() < 1e-9 && (m[2] - 10.0).abs() < 1e-9 && m[3].abs() < 1e-9);
}

/// 切れる所の全部と、切れない所。
#[test]
fn pieces_break_where_chrome_breaks() {
    let whole = at_chars(0, 6);
    let starts = |spans: &[At]| lay(&Case::new("abcdef", spans)).starts();
    assert_eq!(starts(&[whole]), [0]);
    // 頭の字は、何も書いていなくても `placed`
    assert_eq!(lay(&Case::new("ab", &[at_chars(0, 2)])).placed, [true, false]);
    assert_eq!(starts(&[whole, at_chars(2, 4).x(&[9.0])]), [0, 2]);
    assert_eq!(starts(&[whole, at_chars(2, 4).y(&[0.0])]), [0, 2]);
    // 0 でも切れる
    assert_eq!(starts(&[whole.dx(&[0.0, 0.0])]), [0, 1]);
    assert_eq!(starts(&[whole, at_chars(3, 4).dy(&[0.0])]), [0, 3]);
    // `rotate` は後ろの字へ続く
    assert_eq!(starts(&[whole, at_chars(2, 5).rotate(&[0.0])]), [0, 2, 3, 4]);
    // `textLength` は、広げる分だけ：`spacing` は中の字ごとと直後、`spacingAndGlyphs` は切らない。0 と負は書いていないのと同じ
    assert_eq!(starts(&[whole, at_chars(2, 4).length(50.0, LengthFit::Spacing)]), [0, 2, 3, 4]);
    assert_eq!(starts(&[whole, at_chars(2, 4).length(50.0, LengthFit::SpacingAndGlyphs)]), [0]);
    assert_eq!(starts(&[whole.length(0.0, LengthFit::Spacing), at_chars(2, 4).length(-5.0, LengthFit::Spacing)]), [0]);
    // 文字の節の境
    let mut c = Case::new("abcdef", &[whole]);
    c.nodes = vec![0, 2, 5];
    assert_eq!(lay(&c).starts(), [0, 2, 5]);
    // 書体・縮めた大文字の替わる所と、字の間では切れない
    let mut c = Case::new("abcdef", &[whole]).style(|s| s.letter_spacing = 3.0);
    c.runs = vec![(2, 0, 0), (3, 0, marks::SMALL), (6, 0, marks::EMBOLDEN)];
    let l = lay(&c);
    assert_eq!((l.starts(), l.runs.len()), (vec![0], 3));
    // 2 字 × (5 + 3)、縮めた大文字は 10 × 0.7 = 7 px の字で 3.5 + 3
    assert!((l.cells[3].from - (16.0 + 6.5)).abs() < 1e-9, "{:?}", l.cells[3]);
}

/// 寄せ：`x`・`y` を書いた字ごとに、頭の字の要素の値で。頭の `dx` は幅に数えない。
#[test]
fn anchors_work_per_chunk() {
    let l = lay(&Case::new(
        "abcdefg",
        &[
            at_chars(0, 7).x(&[100.0]).dx(&[7.0]).anchor(ChunkAnchor::Middle),
            at_chars(3, 5).y(&[20.0]).anchor(ChunkAnchor::End),
            at_chars(5, 7).x(&[300.0]),
        ],
    ));
    // 頭は 107 から寄せる。y だけを書いた字は、寄せる前の続きの位置（122）から寄せる
    assert_heads(&l, &[(0, 107.0 - 7.5, 0.0), (3, 122.0 - 10.0, 20.0), (5, 300.0, 20.0)]);
}

/// 左の端は始めの最小、右の端は終わりの最大（別々に取る）。2 字以上のかけらは、見えない字の位置（始めと同じ）が右の端にも入る。
#[test]
fn negative_widths_count_as_in_chrome() {
    let end = |text| {
        let c = Case::new(text, &[at_chars(0, text.len() as u32).x(&[100.0]).anchor(ChunkAnchor::End)])
            .style(|s| s.letter_spacing = -20.0);
        lay(&c).heads()[0].1
    };
    // 1 字：幅 5 − 20 = −15 で、右の端は始めの 15 左。2 字以上：右の端は、見えない字の位置（始め）
    assert_eq!((end("a"), end("ab")), (115.0, 100.0));
    let start = Case::new("ab", &[at_chars(0, 2).x(&[100.0]).dx(&[0.0, 0.0])]).style(|s| s.letter_spacing = -20.0);
    // 左の端は、2 つ目の始めの 85
    assert_heads(&lay(&start), &[(0, 115.0, 0.0), (1, 100.0, 0.0)]);
}

/// 字の間を足さない字と、語の間を足す字。
#[test]
fn spacing_skips_hidden_and_joined_chars() {
    let ends = |text: &'static str, run_marks: u32| {
        let mut c = Case::new(text, &[at_chars(0, text.chars().count() as u32)]);
        (c.styles[0].letter_spacing, c.styles[0].word_spacing) = (2.0, 7.0);
        c.runs[0].2 = run_marks;
        lay(&c).cells.iter().map(|c| c.to).collect::<Vec<_>>()
    };
    assert_eq!(ends("a\u{200b}b\u{fffc}", 0), [7.0, 12.0, 19.0, 24.0]);
    assert_eq!(ends("a \u{a0}\u{3000}", 0), [7.0, 21.0, 35.0, 42.0]);
    // つながる文字の区切りでも、空白には足す
    assert_eq!(ends("a b", JOINED_SCRIPT), [5.0, 19.0, 24.0]);
    // 面の外の見えない字には足す
    assert_eq!(ends("\u{e0001}", 0), [7.0]);
}

/// `textLength`（`spacing`）：項目の間を広げ、内側の 1 字目の後ろにも外側の間が入る。範囲の後ろの字は、項目の数 × 間だけ動く。
#[test]
fn text_length_spreads_items() {
    let l = lay(&Case::new("abcd", &[at_chars(0, 4), at_chars(0, 3).length(35.0, LengthFit::Spacing)]));
    // 15 → 35：間は 10。d は 15 + 30
    assert_heads(&l, &[(0, 0.0, 0.0), (1, 15.0, 0.0), (2, 30.0, 0.0), (3, 45.0, 0.0)]);
    // 1 つだけの項目は動かず、後ろの字も動かない
    let l = lay(&Case::new("ab", &[at_chars(0, 2), at_chars(0, 1).length(35.0, LengthFit::Spacing)]));
    assert_heads(&l, &[(0, 0.0, 0.0), (1, 5.0, 0.0)]);
    let mut c = Case::new(
        "abcdefg",
        &[at_chars(0, 7).length(300.0, LengthFit::Spacing), at_chars(2, 5).length(100.0, LengthFit::Spacing)],
    );
    c.nodes = vec![0, 2, 5];
    // 内側：間 42.5・後ろの字は 127.5 動く。外側：今の長さ 162.5・項目 5 つ・間 34.375
    assert_heads(
        &lay(&c),
        &[
            (0, 0.0, 0.0),
            (1, 39.375, 0.0),
            (2, 78.75, 0.0),
            (3, 160.625, 0.0),
            (4, 208.125, 0.0),
            (5, 255.625, 0.0),
            (6, 295.0, 0.0),
        ],
    );
}

/// `textLength`（`spacingAndGlyphs`）：直に持つかけらだけが伸び、内側の解いた要素は位置だけが動く。後ろの字は離れない。
#[test]
fn text_length_stretches_own_pieces() {
    let g = LengthFit::SpacingAndGlyphs;
    let mut c = Case::new("abcd", &[at_chars(0, 4), at_chars(0, 3).length(30.0, g)]);
    c.nodes = vec![0, 3];
    let l = lay(&c);
    assert_heads(&l, &[(0, 0.0, 0.0), (3, 30.0, 0.0)]);
    assert_eq!(l.pieces.iter().map(|p| p.stretch).collect::<Vec<_>>(), [2.0, 1.0]);
    assert_eq!(l.glyphs.iter().map(|g| g.x).collect::<Vec<_>>(), [0.0, 10.0, 20.0, 30.0]);
    // 内側の spacing（bc を 20 に）：b 5・c 20、外側の今の長さは 0〜25、2 倍で b 10・c 40（字形は伸びない）
    let mut c = Case::new("abc", &[at_chars(0, 3).length(50.0, g), at_chars(1, 3).length(20.0, LengthFit::Spacing)]);
    c.nodes = vec![0, 1];
    let l = lay(&c);
    assert_heads(&l, &[(0, 0.0, 0.0), (1, 10.0, 0.0), (2, 40.0, 0.0)]);
    assert_eq!(l.pieces.iter().map(|p| p.stretch).collect::<Vec<_>>(), [2.0, 1.0, 1.0]);
    // 今の長さが 0 なら、書いていないのと同じ
    let c = Case::new("a", &[at_chars(0, 1).length(50.0, g)]).glyphs(&[(0, 0, [0, 0])]);
    assert_eq!(lay(&c).pieces[0].stretch, 1.0);
    // そのとき、中のかけらは外側の項目になる：a・b・c の 3 つで、間は (25 − 5) ÷ 2
    let c = Case::new("abc", &[at_chars(0, 3).length(25.0, LengthFit::Spacing), at_chars(1, 3).length(50.0, g)])
        .glyphs(&[(0, 500, [0, 0]), (1, 0, [0, 0]), (2, 0, [0, 0])]);
    assert_heads(&lay(&c), &[(0, 0.0, 0.0), (1, 15.0, 0.0), (2, 25.0, 0.0)]);
    // 回してから横に伸ばす：縦は変わらない
    let l = lay(&Case::new("a", &[at_chars(0, 1).rotate(&[90.0]).length(50.0, g)]));
    let m = l.pieces[0].linear(1.0);
    assert!((m[1] - 1.0).abs() < 1e-9 && (m[2] - 10.0).abs() < 1e-9, "{m:?}");
}

/// 打ち消し合って 0 になる長さは、丸めの誤差が残っても割らない（書いていないのと同じ）。
#[test]
fn text_length_ignores_widths_that_cancel_out() {
    // 1 字目のかけらが左へ進み、残りの字のかけらが続く：左の端も右の端も、2 つ目のかけらの始め
    let stretched = LengthFit::SpacingAndGlyphs;
    for scale in [1.0, 0.3, 1.7, 3.1] {
        for from in 1..6 {
            let mut c =
                Case::new("abcdefgh", &[at_chars(0, 8), at_chars(from, 8).dx(&[0.3, 0.0]).length(100.0, stretched)]);
            c.glyphs = Some((0..8).map(|i| (i, 0, [0, 0])).collect());
            c.styles[0].letter_spacing = -6.77;
            c.scale = scale;
            let first = lay(&c);
            c.spans[1] = c.spans[1].length(0.0, stretched);
            assert_heads(&first, &lay(&c).heads());
            assert!(first.pieces.iter().all(|p| p.stretch == 1.0), "{scale} {from} {:?}", first.pieces);
        }
    }
}

/// 文字の大きさ：画面の px で 0.01 の下へ切り捨て（`geometricPrecision` は倍率を見ない）、縮めた大文字は整数へ四捨五入。
#[test]
fn sizes_are_cut_on_screen() {
    let size = |v: f64, scale: f64, run_marks: u32, precise: bool| {
        let mut c = Case::new("a", &[at_chars(0, 1)]).style(|s| s.size = v);
        if precise {
            c.styles[0].rendering = TextRendering::GeometricPrecision;
        }
        (c.scale, c.runs[0].2) = (scale, run_marks);
        lay(&c).runs[0]
    };
    let near = |a: f64, b: f64| (a - b).abs() < 1e-12;
    assert!(near(size(12.349, 1.0, 0, false).size, 12.34));
    assert!(near(size(12.349, 2.0, 0, false).size, 24.69 / 2.0));
    assert!(near(size(12.349, 2.0, 0, true).size, 12.34));
    assert!(near(size(15.0, 1.0, marks::SMALL, false).size, 11.0));
    assert!(near(size(15.0, 2.0, marks::SMALL, false).size, 10.5));
    assert!(near(size(0.6, 1.0, marks::SMALL, false).size, 0.0));
    assert!(near(size(15.0, 2.0, marks::SMALL, true).size, 11.0));
    // 先に 0.01 px へ切り捨てると 12.495 → 12 になる
    assert!(near(size(17.8589, 1.0, marks::SMALL, false).size, 13.0));
    // 合成の太字の量も、画面の大きさで決まる（9 px 以下 1/24、36 px 以上 1/32）
    let bold = |v, scale, precise| size(v, scale, marks::EMBOLDEN, precise).synth.bold;
    assert_eq!((bold(9.0, 1.0, false), bold(9.0, 4.0, false), bold(9.0, 4.0, true)), (2731, 2048, 2731));
    assert_eq!(size(20.0, 1.0, marks::SLANT, false).synth, Synth { slant: 16384, bold: 0 });
    assert_eq!(text_scale([3.0, 4.0, -4.0, 3.0]), 5.0);
}

/// 大きさがちょうど 0 の字の間と語の間は、倍率で割れる（`geometricPrecision` は割れない）。
#[test]
fn spacing_of_empty_text_shrinks_with_the_scale() {
    let end = |size: f64, rendering: TextRendering| {
        let mut c = Case::new("a b", &[at_chars(0, 3)]).style(|s| {
            (s.size, s.letter_spacing, s.word_spacing, s.rendering) = (size, 10.0, 4.0, rendering);
        });
        c.scale = 2.0;
        lay(&c).cells[2].to
    };
    assert_eq!(end(0.0, TextRendering::Auto), 17.0);
    assert_eq!(end(0.0, TextRendering::GeometricPrecision), 34.0);
    assert_eq!(end(0.004, TextRendering::Auto), 34.0);
}

/// かけらの幅は、画面の 1/64 px の上へ切り上げて次へ積む。
#[test]
fn widths_round_up_to_the_pixel_grid() {
    let mut c = Case::new("abc", &[at_chars(0, 3).dx(&[0.0, 0.0, 0.0])]).glyphs(&[
        (0, 501, [0, 0]),
        (1, 501, [0, 0]),
        (2, 501, [0, 0]),
    ]);
    // 5.01 × 64 = 320.64 → 321/64
    assert_heads(&lay(&c), &[(0, 0.0, 0.0), (1, 321.0 / 64.0, 0.0), (2, 642.0 / 64.0, 0.0)]);
    c.scale = 4.0;
    // 20.04 × 64 = 1282.56 → 1283/64 を 4 で割る
    assert_heads(&lay(&c), &[(0, 0.0, 0.0), (1, 1283.0 / 256.0, 0.0), (2, 2566.0 / 256.0, 0.0)]);
    // 出力の幅は、切り上げたあと・伸ばす前
    c.spans[0] = at_chars(0, 3).length(2.0 * 3.0 * 1283.0 / 256.0, LengthFit::SpacingAndGlyphs);
    let l = lay(&c);
    let cut = (f64::from(4.0_f32 * 15.03) * 64.0).ceil() / 256.0;
    assert_eq!(l.pieces.iter().map(|p| p.width).collect::<Vec<_>>(), [cut]);
    assert!(l.pieces[0].stretch > 1.9);
}

/// 端の数でも、NaN と ±∞ を出さない。
#[test]
fn extreme_numbers_stay_finite() {
    const BAD: [f64; 9] = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, f64::MAX, f64::MIN, 1e300, -1e300, 5e-324, 0.0];
    let g = LengthFit::SpacingAndGlyphs;
    for scale in BAD.into_iter().chain([1.0, 1e30, 1e-30]) {
        for size in BAD.into_iter().chain([10.0]) {
            for length in [f64::MAX, f64::INFINITY, 5e-324, 1.0] {
                let mut c = Case::new(
                    "ab cd",
                    &[
                        at_chars(0, 5).x(&BAD).y(&BAD).length(length, g),
                        at_chars(1, 5).dx(&BAD).rotate(&BAD).length(length, g),
                    ],
                );
                (c.scale, c.styles[0].size) = (scale, size);
                (c.styles[0].letter_spacing, c.styles[0].word_spacing) = (size, length);
                let l = lay(&c);
                let ok = l.pieces.iter().all(|p| {
                    [p.x, p.y, p.rotate, p.stretch].iter().chain(&p.linear(l.runs[0].size)).all(|v| v.is_finite())
                });
                let ok = ok && l.glyphs.iter().all(|g| g.x.is_finite() && g.y.is_finite());
                let ok = ok && l.cells.iter().all(|c| c.from.is_finite() && c.to.is_finite());
                assert!(ok && l.runs.iter().all(|r| r.size.is_finite()), "{scale} {size} {length}\n{l:?}");
            }
        }
    }
    let all: Vec<f64> = BAD.iter().map(|&v| text_scale([v, 0.0, 0.0, v])).map(usable_scale).collect();
    assert!(all.iter().all(|s| *s > 0.0 && s.is_finite()), "{all:?}");
}

/// 1 字ずつ短くなる `textLength`（`spacing`）の入れ子は、今の長さが段ごとに倍になる。千段を超えても、途中の値まで有限。
#[test]
fn doubling_lengths_stay_finite() {
    let text: &'static str = Box::leak("a".repeat(1500).into_boxed_str());
    for fit in [LengthFit::Spacing, LengthFit::SpacingAndGlyphs] {
        let mut spans: Vec<At> = (2..1500).rev().map(|to| at_chars(0, to).length(1.0, LengthFit::Spacing)).collect();
        spans.insert(0, at_chars(0, 1500).length(1.0, fit));
        let l = lay(&Case::new(text, &spans));
        assert!(l.pieces.iter().all(|p| [p.x, p.y, p.stretch, p.width].iter().all(|v| v.is_finite())));
        assert!(l.cells.iter().all(|c| c.from.is_finite() && c.to.is_finite()));
    }
}

/// 手間は字の数と要素の数の和に比例し、段 × 字にならない。
#[test]
fn work_is_linear() {
    let long: &'static str = Box::leak("abcde ".repeat(1000).into_boxed_str());
    let flat = lay(&Case::new(long, &[at_chars(0, 6000)])).work;
    let nested = |e: At| {
        let spans: Vec<At> = (0..1000).map(|_| e).collect();
        lay(&Case::new(long, &spans)).work
    };
    let turned = lay(&Case::new(long, &[at_chars(0, 6000).rotate(&[1.0])])).work;
    let works = [
        nested(at_chars(0, 6000).rotate(&[1.0])),
        nested(at_chars(0, 6000).length(100.0, LengthFit::Spacing)),
        nested(at_chars(0, 6000).x(&[1.0])),
    ];
    // かけらが字ごとになる分の 1 つの段と、1,000 の要素の分だけ増える
    assert!(works.iter().all(|&w| w < 2 * turned), "{flat} {turned} {works:?}");
    // `spacingAndGlyphs` の入れ子は、決まった段（16）までだけ中をなめ直す
    let stretched = nested(at_chars(0, 6000).rotate(&[1.0]).length(100.0, LengthFit::SpacingAndGlyphs));
    assert!(stretched < 5 * turned, "{turned} {stretched}");
    // 字より長い並びは読まない
    let million: &'static [f64] = Vec::leak(vec![1.0; 1_000_000]);
    let l = lay(&Case::new("a", &[at_chars(0, 1).x(million).rotate(&million[..100_000])]));
    assert!(l.work < 5_000, "{}", l.work);
}
