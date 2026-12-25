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
use crate::text::input::{
    AdjustMetric, CapsVariant, Kerning, Posture, SpacingTrim, Stance, TextChar, TextInput, TextStyle,
};
use crate::text::shaped::RunStance;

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
    stance: Stance::Flat,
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
    keeps: KeptSpaces,
    rtl: bool,
}

fn at_chars(from: u32, to: u32) -> At {
    At {
        from,
        to,
        lists: [&[]; 5],
        length: 0.0,
        fit: LengthFit::Spacing,
        anchor: ChunkAnchor::Start,
        keeps: KeptSpaces::None,
        rtl: false,
    }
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
    fn keeps(self) -> At {
        At { keeps: KeptSpaces::Pre, ..self }
    }
    fn rtl(self) -> At {
        At { rtl: true, ..self }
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
    /// 書体の大きさの調整（縮めた大文字は見ない）
    adjust: f64,
    /// `trak` の量と、字形ごとの、自分に足すか・それより前に足した回数（なければ、足さずに 0）
    track: f64,
    tracks: Vec<(bool, u32)>,
    /// 双方向の段（なければ、どの字も 0）
    levels: Vec<u8>,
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
            adjust: 1.0,
            track: 0.0,
            tracks: Vec::new(),
            levels: Vec::new(),
        }
    }
    /// 段を付け、偶奇の変わり目で区切りを切る。字形は字の順で書き、並べ方に渡す前に、右から左の区切りの中だけ裏返す。
    fn levels(mut self, levels: &[u8]) -> Case {
        assert_eq!(levels.len(), self.text.chars().count());
        let ends = (1..=levels.len()).filter(|&i| i == levels.len() || (levels[i] ^ levels[i - 1]) & 1 != 0);
        self.runs = ends.map(|i| (i as u32, 0, 0)).collect();
        self.levels = levels.to_vec();
        self
    }
    fn tracks(mut self, by: f64, of: &[(bool, u32)]) -> Case {
        (self.track, self.tracks) = (by, of.to_vec());
        self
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
    apart: Vec<bool>,
    runs: Vec<RunLook>,
    pieces: Vec<TextPiece>,
    glyphs: Vec<PlacedGlyph>,
    cells: Vec<PlacedCell>,
    order: Vec<u32>,
    work: u64,
    /// 並べる手間の見積もりの余り
    slack: u64,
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
                keeps: s.keeps,
                rtl: s.rtl,
                pad: [0; 4],
            }
        })
        .collect();
    let mut chars: Vec<TextChar> = c.text.chars().map(|c| TextChar::new(c, 0)).collect();
    for (c, &level) in chars.iter_mut().zip(&c.levels) {
        c.level = level;
    }
    let budget = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let place =
        PlaceInput { spans: &spans, numbers: &numbers, nodes: &c.nodes, scale: c.scale, mode: WritingMode::Horizontal };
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
            let (own, tracks) = c.tracks.get(g as usize).copied().unwrap_or((false, 0));
            let flags = if own { glyph_flags::TRACKED } else { 0 };
            shaped.glyphs.push(RunGlyph { id: GlyphId(1), flags, cluster, source: cluster, pos, tracks }).unwrap();
            g += 1;
        }
        if chars[from as usize].backward() {
            shaped.glyphs.as_mut_slice()[first as usize..].reverse();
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
                stance: RunStance::Flat,
                pad: [0; 3],
                scale: if run_marks & marks::SMALL == 0 { c.adjust } else { 0.7 },
                track: c.track,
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
        directed: false,
    };
    let (work, bytes) = (budget.work(), budget.bytes());
    let out = arrange_text(&budget, &input, &shaped, &place, places.as_slice(), &[]).unwrap();
    let fitted = spans.iter().filter(|s| s.length > 0.0);
    let est = arrange_bound(ArrangeSize {
        chars: chars.len() as u64,
        glyphs: shaped.glyphs.len() as u64,
        runs: shaped.runs.len() as u64,
        spans: spans.len() as u64,
        fitted: fitted.clone().count() as u64,
        levels: fitted.filter(|s| s.fit == LengthFit::SpacingAndGlyphs).count() as u64,
        depth: c.levels.iter().max().map_or(0, |&l| l.into()),
        isolates: 0,
    });
    assert!(budget.work() - work <= est.0 && budget.peak() <= bytes + est.1, "{} {est:?}", budget.work() - work);
    assert!(budget.max_spend() < CANCEL_INTERVAL);
    Laid {
        placed: chars.iter().map(|c| c.placed).collect(),
        apart: chars.iter().map(|c| c.apart).collect(),
        runs: out.runs.as_slice().to_vec(),
        pieces: out.pieces.as_slice().to_vec(),
        glyphs: out.glyphs.as_slice().to_vec(),
        cells: out.cells.as_slice().to_vec(),
        order: out.order.as_slice().to_vec(),
        work: budget.work(),
        slack: est.0 - (budget.work() - work),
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
    // 残りの 2 字目に書いた `dx` は、続くまとまり（b）を動かさず、その次の字へ行く
    let mut c = Case::new("ffibx", &[at_chars(0, 5), at_chars(1, 4).dx(&[0.0, 7.0])]).glyphs(&[
        (0, 900, [0, 0]),
        (3, 500, [0, 0]),
        (4, 500, [0, 0]),
    ]);
    c.nodes = vec![0, 1, 4];
    assert_heads(&lay(&c), &[(0, 0.0, 0.0), (1, 9.0, 0.0), (4, 21.0, 0.0)]);
}

/// `x` を書いた字には、前の字に書いた `dx` は効かない：`textLength` が数える長さは、`x` がないときに並ぶ所（ずれは自分の分だけ）で決まる。
#[test]
fn a_written_x_drops_earlier_shifts() {
    let all = at_chars(0, 3).dx(&[0.0, 7.0]).length(34.0, LengthFit::SpacingAndGlyphs);
    // a は 0..5、b は 12..17、c は 10..15。倍率は 34 ÷ 17（c が 17..22 なら 34 ÷ 22）
    let l = lay(&Case::new("abc", &[all, at_chars(2, 3).x(&[50.0])]));
    assert_heads(&l, &[(0, 0.0, 0.0), (1, 24.0, 0.0), (2, 50.0, 0.0)]);
    assert!(l.pieces.iter().all(|p| p.stretch == 2.0));
}

/// 倍率が 1 でなければ、直の親が替わる節の頭で、組みだけを切る印が立つ（記号でも。`x`・`y` の印は立たない）。`geometricPrecision` と、大きさがちょうど 0
/// の字と、倍率 1 の回転では立たない。
#[test]
fn nodes_break_shaping_when_scaled() {
    let apart = |scale: f64, precise: bool| {
        let mut c = Case::new("ab\u{301}cd", &[at_chars(0, 5), at_chars(2, 4)]);
        (c.nodes, c.scale) = (vec![0, 2, 4], scale);
        if precise {
            c.styles[0].rendering = TextRendering::GeometricPrecision;
        }
        let l = lay(&c);
        assert_eq!(l.placed, [true, false, false, false, false]);
        l.apart
    };
    assert_eq!(apart(2.0, false), [false, false, true, false, true]);
    let turned = text_scale([0.8, 0.6, -0.6, 0.8]);
    for (scale, precise) in [(1.0, false), (2.0, true), (turned, false), (f64::NAN, false)] {
        assert_eq!(apart(scale, precise), [false; 5], "{scale}");
    }
    // どの角度の `rotate` も倍率 1
    for tenth in 0..3600 {
        let (sin, cos) = (f64::from(tenth) / 10.0).to_radians().sin_cos();
        assert_eq!(usable_scale(text_scale([cos, sin, -sin, cos])), 1.0, "{tenth}");
    }
    // 6 桁で書いた回転の行列は 1 にならず、7 桁の 30 度と 15 度は 1 になる（Chrome の実測）
    for (cos, sin, cut) in [
        (0.642788, 0.766044, true),
        (0.866025, 0.5, true),
        (0.965926, 0.258819, true),
        (0.939693, 0.34202, true),
        (0.8660254, 0.5, false),
        (0.9659258, 0.258819, false),
    ] {
        assert_eq!(apart(text_scale([cos, sin, -sin, cos]), false)[4], cut, "{cos}");
    }
    assert!(apart(1.00001, false)[4]);
    // 大きさがちょうど 0 なら切れず、0.001 px なら切れる（Chrome の実測）
    let zero = |size: f64| {
        let mut c = Case::new("ab", &[at_chars(0, 2), at_chars(1, 2)]).style(|s| s.size = size);
        (c.nodes, c.scale) = (vec![0, 1], 2.0);
        lay(&c).apart[1]
    };
    assert_eq!([0.0, 0.001].map(zero), [false, true]);
}

/// 組みが切れるのは、直の親が替わる節の境だけ：コメント・CDATA・空の要素で分かれた同じ親の節では続く（Chrome の実測：カーニングを入れた
/// `A<!-- c -->V` と `A<tspan></tspan>V` の V は、`AV` と同じ所に来る）。かけらは、どの節の境でも切れる。
#[test]
fn nodes_of_one_parent_are_shaped_together() {
    let heads = |spans: &[(u32, u32)]| {
        let spans: Vec<At> = spans.iter().map(|&(from, to)| at_chars(from, to)).collect();
        let mut c = Case::new("abcd", &spans);
        (c.nodes, c.scale) = (vec![0, 1, 2, 3], 2.0);
        let l = lay(&c);
        assert_eq!(l.pieces.len(), 4);
        l.apart
    };
    assert_eq!(heads(&[(0, 4)]), [false; 4]);
    assert_eq!(heads(&[(0, 4), (1, 1), (2, 2)]), [false; 4]);
    // 同じ値の要素が続く・入れ子から戻る・親の字へ戻る
    assert_eq!(heads(&[(0, 4), (0, 1), (1, 2)]), [false, true, true, false]);
    assert_eq!(heads(&[(0, 4), (1, 3), (1, 2)]), [false, true, true, true]);
}

/// 組みを切る字と、かけらの始めの字。`text` は、U+200C を `~`、結合の記号を `^` で書く。
fn joiner_cuts(text: &str, spans: &[At], nodes: &[u32]) -> (Vec<u32>, Vec<u32>) {
    let text: &'static str = Box::leak(text.replace('~', "\u{200c}").replace('^', "\u{323}").into_boxed_str());
    let mut c = Case::new(text, spans);
    c.nodes = nodes.to_vec();
    let l = lay(&c);
    let apart = (0..).zip(&l.apart).filter(|c| *c.1).map(|c| c.0).collect();
    (apart, l.starts())
}

/// 空白を残す書き方の U+200C の前では、倍率によらず、組みもかけらも切れる。見るのは直の親だけ。字の間が負の文では、かけらが分かれるので、
/// 文の始まりが動く（Chrome の実測：Noto Sans 10.3 px の `abc`+U+200C+`def` を字の間 −9 で書くと、始まりが 10 px 違う）。
#[test]
fn kept_spaces_split_before_the_joiner() {
    let all = |n| at_chars(0, n);
    assert_eq!(joiner_cuts("ab~cd", &[all(5).keeps()], &[0]), (vec![2], vec![0, 2]));
    assert_eq!(joiner_cuts("ab~cd", &[all(5)], &[0]), (vec![], vec![0]));
    assert_eq!(joiner_cuts("ab~cd", &[all(5).keeps(), at_chars(1, 4)], &[0, 1, 4]), (vec![], vec![0, 1, 4]));
    assert_eq!(joiner_cuts("ab~cd", &[all(5), at_chars(1, 4).keeps()], &[0, 1, 4]), (vec![2], vec![0, 1, 2, 4]));
    assert_eq!(joiner_cuts("a~~^b", &[all(5).keeps()], &[0]), (vec![1, 2], vec![0, 1, 2]));
    let mut scaled = Case::new("ab\u{200c}cd", &[all(5).keeps()]);
    scaled.scale = 2.0;
    assert_eq!(lay(&scaled).apart, [false, false, true, false, false]);
    // 文の頭の U+200C と、ほかの見えない字では切れない
    for text in ["\u{200c}ab", "a\u{200d}b", "a\u{200b}b", "a\u{2060}b"] {
        let l = lay(&Case::new(text, &[at_chars(0, 3).keeps()]));
        assert_eq!((l.starts(), l.apart), (vec![0], vec![false; 3]), "{text:?}");
    }
    // 字ごとに 5 − 9 = −4 進む（U+200C の後ろにも字の間は入らない）：2 つに分かれると、左の端は 2 つ目の始まり
    let tight = |spans: &[At]| {
        let glyphs: Glyphs = (0..5).map(|i| (i, if i == 2 { 0 } else { 500 }, [0, 0])).collect();
        lay(&Case::new("ab\u{200c}cd", spans).glyphs(&glyphs).style(|s| s.letter_spacing = -9.0)).heads()
    };
    assert_eq!(tight(&[at_chars(0, 5)]), [(0, 0.0, 0.0)]);
    assert_eq!(tight(&[at_chars(0, 5).keeps()]), [(0, 8.0, 0.0), (2, 0.0, 0.0)]);
}

/// 文字の節の頭の U+200C は、空白の書き方にも倍率にもよらず、組みを切る（Chrome の実測：カーニングを入れた `A<tspan>&#x200c;V</tspan>` の V は、
/// `AV` でなく、送りだけの所に来る。U+200D・U+200B・U+2060 では切れない）。
#[test]
fn joiners_break_shaping_at_node_heads() {
    let all = |n| at_chars(0, n);
    assert_eq!(joiner_cuts("a~b", &[all(3), at_chars(1, 3)], &[0, 1]).0, [1]);
    assert_eq!(joiner_cuts("a~b", &[all(3)], &[0, 1]).0, [1]);
    assert_eq!(joiner_cuts("a~b", &[all(3)], &[0, 2]).0, []);
    assert_eq!(joiner_cuts("a~~b", &[all(4)], &[0, 1]).0, [1]);
    assert_eq!(joiner_cuts("a^b", &[all(3)], &[0, 1]).0, []);
    for text in ["a\u{200d}b", "a\u{200b}b", "a\u{2060}b"] {
        assert_eq!(joiner_cuts(text, &[all(3)], &[0, 1]).0, [], "{text:?}");
    }
}

/// `pre-wrap`・`break-spaces` の、文の頭に続く空白のすぐ後ろでは、組みは続くが、かけらは切れる（Chrome の実測：Times New Roman 40 px の
/// 「 AV」で、カーニングは残り、A が `pre` より 1/64 px 右に来る。字の間が負なら、始まりが 1 字分の送りだけ違う）。
#[test]
fn leading_spaces_stand_alone_when_wrapped() {
    let wrap = |s: At| At { keeps: KeptSpaces::Wrap, ..s };
    let cuts = |text: &str| joiner_cuts(text, &[wrap(at_chars(0, text.chars().count() as u32))], &[0]);
    assert_eq!(cuts("  ab c"), (vec![], vec![0, 2]));
    assert_eq!(cuts("a  b "), (vec![], vec![0]));
    assert_eq!(cuts("   "), (vec![], vec![0]));
    assert_eq!(cuts("\u{a0} ab"), (vec![], vec![0]));
    assert_eq!(cuts("  ~ab"), (vec![2], vec![0, 2]));
    assert_eq!(cuts(" ^ab"), (vec![], vec![0, 1]));
    assert_eq!(cuts("~ ab"), (vec![], vec![0]));
    assert_eq!(joiner_cuts("  ab", &[at_chars(0, 4).keeps()], &[0]).1, [0]);
    // 節をまたがない。2 字目から後ろのどこかに `x`・`y` を書くと、切れない
    let parted = |s: At| joiner_cuts("  ab", &[wrap(at_chars(0, 4)), s], &[0, 3]).1;
    assert_eq!(parted(at_chars(3, 4)), [0, 2, 3]);
    assert_eq!(parted(at_chars(3, 4).x(&[9.0])), [0, 3]);
    assert_eq!(parted(at_chars(3, 4).y(&[9.0])), [0, 3]);
    assert_eq!(joiner_cuts("  ab", &[wrap(at_chars(0, 4))], &[0, 1]).1, [0, 1]);
    assert_eq!(joiner_cuts("  ab", &[wrap(at_chars(0, 4).y(&[1.0; 2]))], &[0]).1, [0, 1]);
    assert_eq!(joiner_cuts("  ab", &[wrap(at_chars(0, 4).dx(&[1.0; 2]))], &[0]).1, [0, 1, 2]);
}

/// 頭の空白のすぐ後ろの記号は、空白とのまとまりの残りになる：長さは 0 で、次の字はそのかけらに続き、書いた `rotate` は効かず、`dx` は後ろの字だけを
/// 動かす（Chrome の実測）。
#[test]
fn a_mark_after_leading_spaces_is_left_over() {
    let laid = lay;
    let lay = |s: At| {
        let glyphs = [(0, 500, [0, 0]), (0, 0, [0, 0]), (2, 500, [0, 0]), (3, 500, [0, 0])];
        let c = Case::new(" \u{301}ab", &[At { keeps: KeptSpaces::Wrap, ..s }]).glyphs(&glyphs);
        let l = laid(&c.style(|s| s.letter_spacing = 2.0));
        let at = |c: &PlacedCell| {
            let p = &l.pieces[c.piece as usize];
            (c.chars.from, p.x + c.from, p.rotate)
        };
        l.cells.iter().map(at).collect::<Vec<_>>()
    };
    let all = at_chars(0, 4);
    // 空白 5 ＋ 字の間 2
    assert_eq!(lay(all), [(0, 0.0, 0.0), (1, 7.0, 0.0), (2, 7.0, 0.0), (3, 14.0, 0.0)]);
    assert_eq!(lay(all.rotate(&[0.0, 30.0, 60.0])), [(0, 0.0, 0.0), (1, 7.0, 0.0), (2, 7.0, 0.0), (3, 14.0, 60.0)]);
    assert_eq!(lay(all.dx(&[0.0, 3.0, 4.0])), [(0, 0.0, 0.0), (1, 7.0, 0.0), (2, 7.0, 0.0), (3, 21.0, 0.0)]);
}

/// 節の境で残った記号のすぐ後ろでも、空白を残す書き方の U+200C は新しいかけらを始める：`textLength` の項目に数える（Chrome の実測）。
#[test]
fn kept_joiners_do_not_join_the_leftover() {
    let glyphs = [(0, 500, [0, 0]), (2, 0, [0, 0]), (3, 500, [0, 0])];
    let spread = |s: At| {
        let mut c = Case::new("e\u{301}\u{200c}b", &[s.length(40.0, LengthFit::Spacing)]).glyphs(&glyphs);
        c.nodes = vec![0, 1];
        lay(&c)
    };
    // 今の長さは 10：空きの 30 を、3 つか 2 つに配る
    let all = at_chars(0, 4);
    assert_heads(&spread(all.keeps()), &[(0, 0.0, 0.0), (1, 15.0, 0.0), (2, 25.0, 0.0), (3, 35.0, 0.0)]);
    assert_heads(&spread(all), &[(0, 0.0, 0.0), (1, 20.0, 0.0), (3, 35.0, 0.0)]);
}

/// 空白を残す書き方の節の途中の字に `x`・`y` を書くと、その節のそれより後ろの U+200C では切れない。節の頭の字と、U+200C とその記号のすぐ後ろの字に
/// 書いたものは数えず、`dx`・`rotate` も数えない（Chrome の実測）。
#[test]
fn written_positions_keep_the_joiner_attached() {
    const ONES: [f64; 9] = [1.0; 9];
    let cuts = |text: &str, n: usize| {
        let count = text.chars().count() as u32;
        joiner_cuts(text, &[at_chars(0, count).y(&ONES[..n]).keeps()], &[0]).0
    };
    assert_eq!(cuts("abc~d~e", 1), [3, 5]);
    assert_eq!(cuts("abc~d~e", 2), []);
    assert_eq!(cuts("a~bcd~e", 3), [1, 5]);
    assert_eq!(cuts("a~bcd~e", 4), [1]);
    assert_eq!(cuts("~a~b", 4), [2]);
    assert_eq!(cuts("a~^b~c", 4), [1, 4]);
    assert_eq!(cuts("a^b~c", 2), [3]);
    assert_eq!(cuts("a^b~c", 3), []);
    // 切れない所では、かけらも続く
    let turned = [at_chars(0, 5).dx(&ONES[..2]).rotate(&[0.0]).keeps()];
    assert_eq!(joiner_cuts("ab~cd", &turned, &[0]).0, [2]);
    let held = at_chars(0, 5).x(&ONES[..2]).keeps();
    assert_eq!(joiner_cuts("ab~cd", &[held], &[0]), (vec![], vec![0, 1]));
    // 節の頭の記号は、前の節の U+200C に付いたものと数えない
    assert_eq!(joiner_cuts("a~^b~c", &[at_chars(0, 6), at_chars(2, 6).y(&ONES[..2]).keeps()], &[0, 2]).0, []);
    // 節が替われば、また切れる
    assert_eq!(joiner_cuts("ab~cd~e", &[at_chars(0, 7).x(&ONES[..2]).keeps()], &[0, 3]).0, [5]);
}

/// 前の字に付いて、書いた位置を読み飛ばす字と、読む字（Chrome の実測）。
#[test]
fn extending_chars_take_no_position() {
    let split = |text: &'static str| {
        let l = lay(&Case::new(text, &[at_chars(0, 3).x(&[0.0, 50.0, 90.0]).rotate(&[0.0, 45.0, 0.0])]));
        assert_eq!(l.placed, [true, l.placed[1], true], "{text:?}");
        assert_eq!(l.placed[1], l.pieces.iter().any(|p| p.rotate != 0.0), "{text:?}");
        l.placed[1]
    };
    for text in [
        "ｶ\u{ff9e}b",
        "ﾊ\u{ff9f}b",
        "a\u{200c}b",
        "a\u{301}b",
        "a\u{20dd}b",
        "a\u{9be}b",
        "a\u{d3e}b",
        "a\u{1b35}b",
        "a\u{302e}b",
        "a\u{1d165}b",
        "a\u{e0041}b",
        "a\u{fe0f}b",
        "a\u{3099}b",
    ] {
        assert!(!split(text), "{text:?}");
    }
    for text in
        ["a\u{200d}b", "a\u{903}b", "a\u{93e}b", "a\u{1f3fb}b", "a\u{200b}b", "a\u{2060}b", "a\u{ad}b", "a\u{1160}b"]
    {
        assert!(split(text), "{text:?}");
    }
}

/// 別のまとまりに組まれた記号は、`textLength`（`spacing`）の項目に数える（Chrome の実測：70.26・139.06）。
#[test]
fn a_mark_of_its_own_is_an_item() {
    let mut c = Case::new("a\u{488}bc", &[at_chars(0, 4).length(200.0, LengthFit::Spacing)]);
    c.runs = vec![(1, 0, 0), (2, 0, 0), (4, 0, 0)];
    let gap = (200.0 - 20.0) / 3.0;
    assert_heads(
        &lay(&c),
        &[(0, 0.0, 0.0), (1, 5.0 + gap, 0.0), (2, 2.0 * (5.0 + gap), 0.0), (3, 3.0 * (5.0 + gap), 0.0)],
    );
}

/// 字形の原点：1 つのかけらの 2 つ目の区切りも、前の区切りの後ろに続く。回してから横だけ伸ばす。
#[test]
fn glyph_origins_follow_runs_turns_and_stretches() {
    let g = LengthFit::SpacingAndGlyphs;
    let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
    let mut c = Case::new("abc", &[at_chars(0, 3).length(30.0, g)]).glyphs(&[
        (0, 500, [0, 0]),
        (1, 500, [100, 200]),
        (2, 500, [0, 0]),
    ]);
    c.runs = vec![(1, 0, 0), (3, 0, marks::EMBOLDEN)];
    let l = lay(&c);
    assert_eq!(
        l.glyphs.iter().map(|g| (g.x, g.y, g.run)).collect::<Vec<_>>(),
        [(0.0, 0.0, 0), (12.0, -2.0, 1), (20.0, 0.0, 1)]
    );
    assert_eq!(l.cells.iter().map(|c| (c.from, c.to)).collect::<Vec<_>>(), [(0.0, 5.0), (5.0, 10.0), (10.0, 15.0)]);
    // かけらの中の (1, −2) を 30 度回して、横に 10 倍
    let c = Case::new("a", &[at_chars(0, 1).rotate(&[30.0]).length(50.0, g)]).glyphs(&[(0, 500, [100, 200])]);
    let (l, cos) = (lay(&c), 0.75f64.sqrt());
    assert!(near(l.glyphs[0].x, 10.0 * (cos + 1.0)) && near(l.glyphs[0].y, 0.5 - 2.0 * cos), "{:?}", l.glyphs);
}

/// 倍率の違う節（`geometricPrecision` の混ざり）は、それぞれの刻みで切り上げた幅を、ユーザー単位で積む。
#[test]
fn widths_of_mixed_scales_add_up() {
    let mut c = Case::new("abcd", &[at_chars(0, 4)]).glyphs(&[
        (0, 501, [0, 0]),
        (1, 501, [0, 0]),
        (2, 501, [0, 0]),
        (3, 501, [0, 0]),
    ]);
    c.styles.push(TextStyle { rendering: TextRendering::GeometricPrecision, ..PLAIN });
    (c.nodes, c.scale) = (vec![0, 1, 2, 3], 3.0);
    c.runs = vec![(1, 0, 0), (3, 1, 0), (4, 0, 0)];
    let l = lay(&c);
    // 画面で 15.03 px → 962/64 px、精密は 5.01 → 321/64
    let (a, b) = (962.0 / 64.0 / 3.0, 321.0 / 64.0);
    assert_heads(&l, &[(0, 0.0, 0.0), (1, a, 0.0), (2, a + b, 0.0), (3, a + 2.0 * b, 0.0)]);
    assert_eq!(l.runs.iter().map(|r| r.scale).collect::<Vec<_>>(), [3.0, 1.0, 3.0]);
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

/// 合字の途中の字に書いた `dx` は、その字の見えない位置を動かし、寄せと `textLength` の端に入る（Chrome の実測：`dx="0 -5 -5 -5"` の
/// 「ffibc」は 10 右から始まり、`text-anchor="end"` の「bffi」は、終わりの i の `dx` が 30 なら、その分だけ左に来る）。
#[test]
fn inner_shifts_move_the_hidden_ends() {
    let lay = |dx: &'static [f64], anchor, length: f64| {
        let e = at_chars(0, 5).x(&[300.0]).dx(dx).anchor(anchor).length(length, LengthFit::SpacingAndGlyphs);
        lay(&Case::new("ffibc", &[e]).glyphs(&[(0, 1500, [0, 0]), (3, 500, [0, 0]), (4, 500, [0, 0])]))
    };
    let (start, end) = (ChunkAnchor::Start, ChunkAnchor::End);
    assert_heads(&lay(&[0.0, -5.0, -5.0, -5.0], start, 0.0), &[(0, 310.0, 0.0), (3, 310.0, 0.0)]);
    assert_heads(&lay(&[0.0, 30.0, -50.0], start, 0.0), &[(0, 320.0, 0.0), (3, 315.0, 0.0)]);
    assert_heads(&lay(&[0.0, 5.0, 5.0, 5.0], start, 0.0), &[(0, 300.0, 0.0), (3, 330.0, 0.0)]);
    assert_heads(&lay(&[0.0, 40.0, -50.0], end, 0.0), &[(0, 260.0, 0.0), (3, 265.0, 0.0)]);
    // 端から端は −10 から 10 までの 20 なので、2 倍に伸びる
    assert_heads(&lay(&[0.0, -5.0, -5.0, -5.0], start, 50.0), &[(0, 320.0, 0.0), (3, 320.0, 0.0)]);
}

/// まとまりの途中の字に書いた `dx`・`dy` は、次のまとまりの頭が `x`・`y` を持てば、その向きだけ消える。前の字に付く字に書いたものは、次の字に
/// `x` があっても足される（Chrome の実測）。
#[test]
fn written_positions_drop_the_shifts_before_them() {
    let lay = |text, glyphs: &[(u32, i32, [i32; 2])], x: &'static [f64], y: &'static [f64]| {
        let e = at_chars(0, 4).x(&[50.0]).y(&[50.0]).dx(&[0.0, 30.0]).dy(&[0.0, 7.0]);
        lay(&Case::new(text, &[e, at_chars(2, 4).x(x).y(y)]).glyphs(glyphs))
    };
    let joined: &[(u32, i32, [i32; 2])] = &[(0, 1000, [0, 0]), (2, 500, [0, 0]), (3, 500, [0, 0])];
    let lig = |x, y| lay("fibc", joined, x, y);
    assert_heads(&lig(&[], &[]), &[(0, 50.0, 50.0), (2, 90.0, 57.0)]);
    assert_heads(&lig(&[200.0], &[]), &[(0, 50.0, 50.0), (2, 200.0, 57.0)]);
    assert_heads(&lig(&[], &[90.0]), &[(0, 50.0, 50.0), (2, 90.0, 90.0)]);
    assert_heads(&lig(&[200.0], &[90.0]), &[(0, 50.0, 50.0), (2, 200.0, 90.0)]);
    assert_heads(&lay("f\u{323}bc", joined, &[200.0], &[90.0]), &[(0, 50.0, 50.0), (2, 230.0, 97.0)]);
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

/// 字形の線形の変形は、縦を裏返し、回してから横だけ伸ばす。原点の置き方（[`TextPiece::point`]）と同じ変形。
#[test]
fn glyphs_turn_then_stretch() {
    // 幅 5 を 20 に伸ばす
    let piece = |degrees: f64| {
        let e = at_chars(0, 1).rotate(Box::leak(Box::new([degrees]))).length(20.0, LengthFit::SpacingAndGlyphs);
        lay(&Case::new("a", &[e])).pieces[0]
    };
    assert_eq!(piece(0.0).linear(10.0), [40.0, 0.0, 0.0, -10.0]);
    let (p, half) = (piece(30.0), 0.75f64.sqrt());
    let want = [p.stretch * 10.0 * half, 5.0, p.stretch * 5.0, -10.0 * half];
    let m = p.linear(10.0);
    assert!(p.stretch > 1.0 && m.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-9), "{m:?} {want:?}");
    // 1 em の点 (0.3, 0.7) は、かけらの中の (3, −7)
    let q = p.point(turn_of(p.rotate), 3.0, -7.0);
    let to = [p.x + m[0] * 0.3 + m[2] * 0.7, p.y + m[1] * 0.3 + m[3] * 0.7];
    assert!((q.0 - to[0]).abs() < 1e-9 && (q.1 - to[1]).abs() < 1e-9, "{q:?} {to:?}");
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
    assert_eq!(ends("a b", marks::CURSIVE), [5.0, 19.0, 24.0]);
    // 面の外の見えない字には足す
    assert_eq!(ends("\u{e0001}", 0), [7.0]);
}

/// `trak` の量（1 em 10 px の 100 単位は 1 px）：字形の位置には、それより前に足した回数だけ入る。まとまり・区切り・かけらの終わりには、足した
/// 字形の数だけ入り、次の字形や最後の字形の回数には依らない。
#[test]
fn tracking_follows_the_flags_of_glyphs() {
    const YES: bool = true;
    const NO: bool = false;
    let all = |text: &str| [at_chars(0, text.chars().count() as u32)];
    let lay_text = |text: &'static str, glyphs: &[(u32, i32, [i32; 2])], counts: &[(bool, u32)]| {
        let l = lay(&Case::new(text, &all(text)).glyphs(glyphs).tracks(100.0, counts));
        let xs = l.glyphs.iter().map(|g| g.x).collect::<Vec<_>>();
        (l.cells.iter().map(|c| (c.from, c.to)).collect::<Vec<_>>(), xs)
    };
    let wide = |c: u32| (c, 500, [0, 0]);
    let three = [(0.0, 6.0), (6.0, 12.0), (12.0, 18.0)];
    assert_eq!(
        lay_text("abc", &[wide(0), wide(1), wide(2)], &[(YES, 0), (YES, 1), (YES, 2)]),
        (three.to_vec(), vec![0.0, 6.0, 12.0])
    );
    // 記号の字形は、前の字の後ろ。付いた記号の回数は、前の字の分だけ戻っている
    let marked = [wide(0), (0, 0, [-200, 0]), wide(2)];
    let two = vec![(0.0, 6.0), (6.0, 12.0)];
    assert_eq!(lay_text("a\u{301}b", &marked, &[(YES, 0), (NO, 1), (YES, 1)]), (two.clone(), vec![0.0, 4.0, 6.0]));
    assert_eq!(lay_text("a\u{301}b", &marked, &[(YES, 0), (NO, 0), (YES, 1)]), (two, vec![0.0, 3.0, 6.0]));
    // 次のまとまりが、前の字に付いた記号で始まる（U+200C は自分だけのまとまり）：前のまとまりの終わりは、戻らない
    let attached = [wide(0), (1, 0, [0, 0]), (2, 0, [-200, 0]), wide(3)];
    assert_eq!(
        lay_text("a\u{200c}\u{301}b", &attached, &[(YES, 0), (NO, 1), (NO, 0), (YES, 1)]),
        (vec![(0.0, 6.0), (6.0, 6.0), (6.0, 6.0), (6.0, 12.0)], vec![0.0, 6.0, 3.0, 6.0])
    );
    // 先の字形に付く字形：位置だけが先へ進み、まとまりの境は動かない
    let ahead = [(0, 0, [600, 0]), wide(1), wide(2), wide(3)];
    assert_eq!(
        lay_text("\u{301}abc", &ahead, &[(NO, 2), (YES, 0), (YES, 1), (YES, 2)]),
        (vec![(0.0, 0.0), (0.0, 6.0), (6.0, 12.0), (12.0, 18.0)], vec![8.0, 0.0, 6.0, 12.0])
    );
    // 付いた先が後ろの並びの側で、回数が、並びの足す字形の数を超える：位置だけが付いた先へ進み、まとまりの終わりは動かない
    let beyond = lay_text("ab", &[wide(0), (1, 500, [900, 0])], &[(YES, 0), (YES, 3)]);
    assert_eq!(beyond, (vec![(0.0, 6.0), (6.0, 12.0)], vec![0.0, 17.0]));
    // 子音のつながりの 2 つ目にも足す：あとに字が続いても、そこで区切りが終わっても同じ
    let joined = [wide(0), (0, 500, [0, 0]), (0, 500, [0, 0]), wide(3)];
    let counts = [(YES, 0), (NO, 1), (YES, 1), (YES, 2)];
    let (cells, xs) = lay_text("\u{a97}\u{acd}\u{ab2}a", &joined, &counts);
    assert_eq!((cells, xs), (vec![(0.0, 17.0), (17.0, 23.0)], vec![0.0, 6.0, 11.0, 17.0]));
    // 区切りの終わり：つながり・足さない記号・足す記号（付いていても、離れていても）・見えない字・1 字からできた 2 つの字形
    let last = |text: &'static str, glyphs: &[(u32, i32, [i32; 2])], counts: &[(bool, u32)]| {
        lay_text(text, glyphs, counts).0.last().unwrap().1
    };
    assert_eq!(last("\u{a97}\u{acd}\u{ab2}", &joined[..3], &counts[..3]), 17.0);
    assert_eq!(last("a\u{301}", &marked[..2], &[(YES, 0), (NO, 1)]), 6.0);
    assert_eq!(last("a\u{301}", &marked[..2], &[(YES, 0), (NO, 0)]), 6.0);
    assert_eq!(last("a\u{301}", &marked[..2], &[(YES, 0), (YES, 1)]), 7.0);
    assert_eq!(last("a\u{301}", &marked[..2], &[(YES, 0), (YES, 0)]), 7.0);
    assert_eq!(last("a\u{200b}", &[wide(0), (1, 0, [0, 0])], &[(YES, 0), (NO, 1)]), 6.0);
    assert_eq!(last("a", &[wide(0), wide(0)], &[(YES, 0), (YES, 1)]), 12.0);
    // かけらが切れても、区切りが替わっても、そこから数え直す
    let glyphs = [wide(0), wide(1), wide(2)];
    let mut c = Case::new("abc", &[at_chars(0, 3), at_chars(1, 2).dx(&[4.0])]).glyphs(&glyphs);
    c = c.tracks(100.0, &[(YES, 0), (YES, 1), (YES, 2)]);
    let l = lay(&c);
    assert_eq!(l.cells.iter().map(|c| (c.from, c.to)).collect::<Vec<_>>(), [(0.0, 6.0), (0.0, 6.0), (6.0, 12.0)]);
    // 量は、1 回ごとには切り捨てない（切れば 0）：3/4 × 1/65,536 px を 100 回で、75/65,536 px
    let count = 100;
    let text: &'static str = Box::leak("a".repeat(count as usize).into_boxed_str());
    let counts: Vec<(bool, u32)> = (0..count).map(|i| (YES, i)).collect();
    let none: Glyphs = (0..count).map(|i| (i, 0, [0, 0])).collect();
    let l = lay(&Case::new(text, &all(text)).glyphs(&none).tracks(100.0 * 0.75 / 65536.0, &counts));
    assert!((l.cells.last().unwrap().to * 65536.0 - 75.0).abs() < 1e-6, "{:?}", l.cells.last());
    let mut c = Case::new("abc", &all("abc")).glyphs(&glyphs).tracks(100.0, &[(YES, 0), (YES, 1), (YES, 0)]);
    c.runs = vec![(2, 0, 0), (3, 0, 0)];
    assert_eq!(lay(&c).cells.iter().map(|c| (c.from, c.to)).collect::<Vec<_>>(), three);
    // かけらの頭が、前のかけらの字に付いた記号でも、前のかけらの幅と、かけらの中の後ろの字は変わらない
    let mut c = Case::new("a\u{200c}\u{301}b", &all("a\u{200c}\u{301}b")).glyphs(&attached);
    c = c.tracks(100.0, &[(YES, 0), (NO, 1), (NO, 0), (YES, 1)]);
    c.nodes = vec![0, 2];
    let l = lay(&c);
    assert_eq!(l.pieces.iter().map(|p| (p.x, p.width)).collect::<Vec<_>>(), [(0.0, 6.0), (6.0, 6.0)]);
    assert_eq!(l.glyphs.iter().map(|g| g.x).collect::<Vec<_>>(), [0.0, 6.0, 3.0, 6.0]);
}

/// `textLength`（`spacing`）：項目の間を広げ、内側の 1 字目の後ろにも外側の間が入る。範囲の後ろの字は、項目の数 × 間だけ動く。
#[test]
fn text_length_spreads_items() {
    let l = lay(&Case::new("abcd", &[at_chars(0, 4), at_chars(0, 3).length(35.0, LengthFit::Spacing)]));
    // 15 → 35：間は 10。d は 15 + 30
    assert_heads(&l, &[(0, 0.0, 0.0), (1, 15.0, 0.0), (2, 30.0, 0.0), (3, 45.0, 0.0)]);
    // 後ろの字のずれは、`x` か `y` を書いた字で終わる
    let text = at_chars(0, 5);
    let l =
        lay(&Case::new("abcde", &[text, at_chars(0, 2).length(30.0, LengthFit::Spacing), at_chars(3, 5).y(&[7.0])]));
    assert_heads(&l, &[(0, 0.0, 0.0), (1, 25.0, 0.0), (2, 50.0, 0.0), (3, 15.0, 7.0)]);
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

/// 右から左の区切りの字形とまとまりは、かけらの左の端から測る。字の間は、字形の右に入る（Chrome の実測）。
#[test]
fn backward_pieces_are_measured_from_the_left() {
    let c = Case::new("אבג", &[at_chars(0, 3).x(&[100.0])])
        .glyphs(&[(0, 500, [0, 0]), (1, 700, [0, 0]), (2, 300, [40, 0])])
        .levels(&[1, 1, 1])
        .style(|s| s.letter_spacing = 10.0);
    let l = lay(&c);
    assert_heads(&l, &[(0, 100.0, 0.0)]);
    assert_eq!(l.pieces[0].width, 45.0);
    let near = |a: &[f64], b: &[f64]| a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-9);
    // 左から ג・ב・א
    assert!(near(&l.glyphs.iter().map(|g| g.x).collect::<Vec<_>>(), &[100.4, 113.0, 130.0]), "{:?}", l.glyphs);
    assert_eq!(l.glyphs.iter().map(|g| g.glyph).collect::<Vec<_>>(), [0, 1, 2]);
    // まとまりは字の順
    let cells: Vec<f64> = l.cells.iter().flat_map(|c| [c.from, c.to]).collect();
    assert!(near(&cells, &[30.0, 45.0, 13.0, 30.0, 0.0, 13.0]), "{cells:?}");
    // 回す軸は、どの字も左の端
    let l = lay(&Case::new("אבג", &[at_chars(0, 3).rotate(&[0.0, 90.0, 0.0])]).levels(&[1, 1, 1]));
    assert_heads(&l, &[(0, 10.0, 0.0), (1, 5.0, 0.0), (2, 0.0, 0.0)]);
}

/// 送りは見た目の順に積み、`x`・`dx` の並びは字の順に効く（Chrome の実測）。
#[test]
fn advances_follow_the_eye_and_shifts_follow_the_text() {
    let mixed = [0, 0, 1, 1, 1, 0, 0];
    let l = lay(&Case::new("abאבגcd", &[at_chars(0, 7).dx(&[0.0, 0.0, 0.0, 7.0])]).levels(&mixed));
    assert_heads(&l, &[(0, 0.0, 0.0), (1, 5.0, 0.0), (2, 20.0, 0.0), (3, 17.0, 0.0), (5, 32.0, 0.0)]);
    assert_eq!(l.order, [0, 1, 3, 2, 4]);
    // 段だけが深くなる所（右から左の中の数）でも切れ、数は左から右のまま
    let l = lay(&Case::new("אב12גד", &[at_chars(0, 6)]).levels(&[1, 1, 2, 2, 1, 1]));
    assert_heads(&l, &[(0, 20.0, 0.0), (2, 10.0, 0.0), (4, 0.0, 0.0)]);
    assert_eq!(l.order, [2, 1, 0]);
    // 段が 2 つ違うだけでも切る
    let l = lay(&Case::new("abcd", &[at_chars(0, 4)]).levels(&[0, 0, 2, 2]));
    assert_eq!((l.starts(), l.order), (vec![0, 2], vec![0, 1]));
    // `x` は字の順に塊を作り、塊の左の端がそこに来る
    let l = lay(&Case::new("אבגד", &[at_chars(0, 4).x(&[100.0, 100.0, 50.0])]).levels(&[1; 4]));
    assert_heads(&l, &[(0, 100.0, 0.0), (1, 100.0, 0.0), (2, 50.0, 0.0)]);
    // `dx` の累計は字の順。左の端はいちばん左のかけら
    let l = lay(&Case::new("אבגד", &[at_chars(0, 4).x(&[100.0]).dx(&[0.0, 1.0, 0.0, 2.0])]).levels(&[1; 4]));
    assert_heads(&l, &[(0, 112.0, 0.0), (1, 108.0, 0.0), (2, 103.0, 0.0), (3, 100.0, 0.0)]);
}

/// 寄せの始めと終わりは、塊の 1 字目の要素の `direction` で入れ替わる（字の向きには依らない）。
#[test]
fn directions_swap_the_ends_of_anchors() {
    let x = |text, levels: &[u8], anchor, rtl| {
        let at = at_chars(0, 4).x(&[100.0]).anchor(anchor);
        lay(&Case::new(text, &[if rtl { at.rtl() } else { at }]).levels(levels)).pieces[0].x
    };
    use ChunkAnchor::{End, Middle, Start};
    for (text, levels) in [("אבגד", &[1u8; 4]), ("abcd", &[0; 4]), ("abcd", &[2; 4])] {
        assert_eq!([Start, Middle, End].map(|a| x(text, levels, a, false)), [100.0, 90.0, 80.0]);
        assert_eq!([Start, Middle, End].map(|a| x(text, levels, a, true)), [80.0, 90.0, 100.0]);
    }
}

/// 合字の途中の字に書いた `dx` の見えない位置は、右から左でも、かけらの左の端から測る（Chrome の実測）。
#[test]
fn hidden_places_count_from_the_left() {
    let c = Case::new("לאב", &[at_chars(0, 3).dx(&[0.0, -20.0, 20.0])])
        .glyphs(&[(0, 1000, [0, 0]), (2, 500, [0, 0])])
        .levels(&[1; 3]);
    // 合字は 5 から。見えない位置は 5 − 20
    assert_heads(&lay(&c), &[(0, 20.0, 0.0), (2, 15.0, 0.0)]);
}

/// `textLength` は見た目の順に広げる。要素が見た目で割れれば、間に挟まった外の字は、字の順で後ろなら、項目の数だけ動く。外側の要素の間は、内側の
/// 要素の、字の順で 1 つ目のかけらの後ろに入る（どれも Chrome の実測と同じ形）。
#[test]
fn text_length_follows_the_eye() {
    // 見た目は x a b ד ג ב א y z
    let levels = [0, 0, 0, 1, 1, 1, 1, 0, 0];
    let case = |outer: f64, fit| {
        let outer = at_chars(0, 9).length(outer, LengthFit::Spacing);
        let mut c = Case::new("xabאבגדyz", &[outer, at_chars(1, 5).length(60.0, fit)]).levels(&levels);
        c.nodes = vec![0, 1, 5];
        c
    };
    let spread = LengthFit::Spacing;
    let l = lay(&case(0.0, spread));
    assert_heads(
        &l,
        &[(0, 0.0, 0.0), (1, 5.0, 0.0), (2, 20.0, 0.0), (3, 60.0, 0.0), (4, 45.0, 0.0), (5, 55.0, 0.0), (7, 75.0, 0.0)],
    );
    // 塗る順は、動かす前の見た目の順のまま
    assert_eq!(l.order, [0, 1, 2, 5, 4, 3, 6]);
    assert_heads(
        &lay(&case(135.0, spread)),
        &[
            (0, 0.0, 0.0),
            (1, 15.0, 0.0),
            (2, 40.0, 0.0),
            (3, 100.0, 0.0),
            (4, 85.0, 0.0),
            (5, 90.0, 0.0),
            (6, 75.0, 0.0),
            (7, 115.0, 0.0),
            (8, 130.0, 0.0),
        ],
    );
    // 伸ばすときは、左の端から 2 倍。後ろの字は、増えた長さだけ
    let l = lay(&case(0.0, LengthFit::SpacingAndGlyphs));
    assert_heads(&l, &[(0, 0.0, 0.0), (1, 5.0, 0.0), (3, 45.0, 0.0), (5, 45.0, 0.0), (7, 65.0, 0.0)]);
    assert_eq!(l.pieces.iter().map(|p| p.stretch).collect::<Vec<_>>(), [1.0, 2.0, 2.0, 1.0, 1.0]);
    assert_eq!(l.glyphs[3..5].iter().map(|g| g.x).collect::<Vec<_>>(), [45.0, 55.0]);
}

/// 木からは来ない範囲（親の終わりをはみ出す子）でも、`rotate` と、`textLength` の入れ子は、親の終わりで止まる。
#[test]
fn children_end_with_their_parents() {
    let of = |parent: At, child: At| {
        let l = lay(&Case::new("abcd", &[at_chars(0, 4), parent, child]));
        (l.glyphs.iter().map(|g| (g.x, g.y)).collect::<Vec<_>>(), l.pieces.iter().map(|p| p.rotate).collect::<Vec<_>>())
    };
    let parent = at_chars(0, 3);
    let turned = |to: u32| of(parent, at_chars(1, to).rotate(&[30.0]));
    assert_eq!(turned(4), turned(3));
    assert_eq!(turned(4).1, [0.0, 30.0, 30.0]);
    for fit in [LengthFit::Spacing, LengthFit::SpacingAndGlyphs] {
        let parent = parent.length(60.0, fit);
        let long = |to: u32| of(parent, at_chars(1, to).length(100.0, fit));
        assert_eq!(long(4), long(3), "{fit:?}");
    }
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
    // 積は f32（f64 なら 31.499… → 31）
    assert!(near(size(45.0, 1.0, marks::SMALL, false).size, 32.0));
    // 画面の px にしてから 0.7 を掛ける（先に 0.7 を掛けると、f32 の積は 31 と 74 になる）
    assert_eq!((size(18.0, 2.5, marks::SMALL, false).px, size(100.0, 1.05, marks::SMALL, false).px), (32.0, 73.0));
    // `size × scale` では、ちょうどに戻らない（14.399999999999999）
    let look = size(12.0, 1.2, 0, false);
    assert_eq!((look.px, look.scale), (14.4, 1.2));
    assert_ne!(look.size * look.scale, look.px);
    // 先に 0.01 px へ切り捨てると 12.495 → 12 になる
    assert!(near(size(17.8589, 1.0, marks::SMALL, false).size, 13.0));
    // 合成の太字の量も、画面の大きさで決まる（9 px 以下 1/24、36 px 以上 1/32）
    let bold = |v, scale, precise| size(v, scale, marks::EMBOLDEN, precise).synth.bold;
    assert_eq!((bold(9.0, 1.0, false), bold(9.0, 4.0, false), bold(9.0, 4.0, true)), (2731, 2048, 2731));
    assert_eq!(size(20.0, 1.0, marks::SLANT, false).synth, Synth { slant: 16384, bold: 0 });
    assert_eq!(text_scale([3.0, 4.0, -4.0, 3.0]), 5.0);
    // 縦横で違う拡大と歪み：4 つの成分の二乗の和の半分
    assert!(near(text_scale([2.0, 0.0, 0.0, 5.0]), 14.5f64.sqrt()));
    assert!(near(text_scale([1.0, 2.0, 0.5, 3.0]), 7.125f64.sqrt()));
    // 変形の数は f32 に丸める
    assert!(near(text_scale([0.1, 0.0, 0.0, 0.1]), f64::from(0.1f32)));
    // 書体の大きさの調整は、切り捨てる前の大きさに掛ける（先に切り捨てると 18.51）
    let mut c = Case::new("a", &[at_chars(0, 1)]).style(|s| s.size = 12.349);
    c.adjust = 1.5;
    assert!(near(lay(&c).runs[0].size, 18.52));
    // 0.01 px の境では、f32 の積の順で変わる：画面の px に、f32 に丸めた調整を掛ける（x の高さが 1120 ÷ 2048 の Menlo での、Chrome の実測）
    for (v, scale, adjust, px) in
        [(42.0, 1.0, 0.45f32, 34.56), (75.0, 1.0, 0.21, 28.79), (46.0, 3.0, 0.35, 88.32), (65.1, 1.5, 0.5, 89.27)]
    {
        let mut c = Case::new("a", &[at_chars(0, 1)]).style(|s| s.size = v);
        (c.scale, c.adjust) = (scale, f64::from(adjust) / 0.546875);
        assert_eq!(lay(&c).runs[0].px, px, "{v} {scale} {adjust}");
    }
}

/// 字形の送りと字の間・語の間は、別々に、画面の px を f32 に丸めてから 1/65,536 px の 0 の側へ切り捨てる。1/64 px の境のすぐ上に来る字では、
/// 切り上げの 1 目盛りが字の数だけ違う（Chrome の実測：Source Sans Pro 13.3333 px の数字は、どれも 6.625 px ずつ進む）。
#[test]
fn steps_are_cut_to_fixed_point() {
    let step = |units: i32, size: f64, letter: f64, word: f64, scale: f64| {
        let mut c = Case::new("\u{a0}\u{a0}", &[at_chars(0, 2).rotate(&[0.0])]);
        c = c
            .style(|s| (s.size, s.letter_spacing, s.word_spacing) = (size, letter, word))
            .glyphs(&[(0, units, [0, 0]), (1, units, [0, 0])]);
        c.scale = scale;
        (lay(&c).pieces[1].x - lay(&c).pieces[0].x) * scale * 64.0
    };
    // 497 × 13.33 ÷ 1000 × 64 ＝ 424.00064
    assert_eq!(step(497, 13.3333, 0.0, 0.0, 1.0), 424.0);
    assert_eq!(step(497, 13.35, 0.0, 0.0, 1.0), 425.0);
    // 大きさも f32 に丸めてから掛ける（f64 のままなら、ちょうど 273 目盛りに切れる）
    assert_eq!(step(492, 8.6701, 0.0, 0.0, 1.0), 274.0);
    // 256 px を超える字は、1 em に対する比を先に f32 に丸める（Chrome の実測：Source Sans Pro の H。逆の順なら 10,660 と 11,963 になる）
    assert_eq!((step(652, 255.44, 0.0, 0.0, 1.0), step(652, 286.69, 0.0, 0.0, 1.0)), (10659.0, 11964.0));
    // 順が替わるのは 256 px（Chrome の実測：M PLUS 1p の Z と b。逆の順なら 10,450 と 9,492）
    assert_eq!((step(637, 255.99, 0.2, 0.0, 1.0), step(578, 256.05, 0.3, 0.0, 1.0)), (10449.0, 9491.0));
    // 1 em の px ÷ upem を先に割る（掛けてから割ると、f32 への丸めの真ん中に来て、6,922 目盛りになる）
    assert_eq!(step(670, 169.73, -5.57846738, 0.0, 1.0), 6921.0);
    // px ÷ upem は f64 のまま掛ける（f32 に丸めると 4,115 目盛り。Chrome の実測：Source Sans Pro の数字）
    assert_eq!(step(497, 129.37, 0.0, 0.0, 1.0), 4116.0);
    // 幅は、足した px のまま切り上げる（倍率で割って掛け戻すと、f32 への丸めの真ん中から動いて、25,716 目盛りになる）
    assert!((step(652, 202.0, -2.09, 0.0, 3.1) - 25715.0).abs() < 1e-6);
    // 間も倍率も、f32 に丸めてから掛ける（どちらか片方だけでも、丸めずに掛けると 206 目盛り）
    assert_eq!((step(0, 10.0, 1.8933912, 0.0, 1.7), step(0, 10.0, 0.0, 1.8933912, 1.7)), (207.0, 207.0));
    // 1/64 px ＋ 0.9/65,536 px の間は 1 目盛り、1.1/65,536 px 余れば 2 目盛り
    let past = |v: f64| 1.0 / 64.0 + v / 65536.0;
    assert_eq!((step(0, 10.0, past(0.9), 0.0, 1.0), step(0, 10.0, past(1.1), 0.0, 1.0)), (1.0, 2.0));
    assert_eq!((step(0, 10.0, 0.0, past(0.9), 1.0), step(0, 10.0, 0.0, past(1.1), 1.0)), (1.0, 2.0));
    // 別々に切る（和を切ると 1.2/65,536 px 余る）・負の間は 0 の側へ・倍率を掛けてから切る
    assert_eq!(step(0, 10.0, past(0.6), 0.6 / 65536.0, 1.0), 1.0);
    // 送りは 848 目盛りと 1/65,536 px。−0.9/65,536 px の間を下へ切れば、余りがなくなる
    assert_eq!(step(994, 13.3333, -0.9 / 65536.0, 0.0, 1.0), 849.0);
    assert_eq!((step(0, 10.0, past(0.9) / 4.0, 0.0, 4.0), step(0, 10.0, past(1.1) / 4.0, 0.0, 4.0)), (1.0, 2.0));
}

/// 版に入る端の値：位置は 2⁹⁶ で頭打ち、`spacingAndGlyphs` の倍率は 2⁶⁰ まで、幅の切り上げは 2²⁵ px まで、画面への倍率は 2^±60 まで（外は 1）で、1 との
/// 差が 4.3 × 10⁻⁸ までなら 1、`spacingAndGlyphs` の今の長さは、両端の和の 2⁻³⁰ より大きいときだけ使う。
#[test]
fn limits_are_fixed() {
    let two = |n: i32| 2.0f64.powi(n);
    let x = |v: f64| lay(&Case::new("a", &[at_chars(0, 1).x(Box::leak(Box::new([v])))])).pieces[0].x;
    assert_eq!((x(two(95)), x(two(97)), x(-two(97))), (two(95), two(96), -two(96)));
    // 今の長さは 5
    let k = |v: f64| lay(&Case::new("a", &[at_chars(0, 1).length(v, LengthFit::SpacingAndGlyphs)])).pieces[0].stretch;
    assert_eq!((k(5.0 * two(60)), k(5.0 * two(61))), (two(60), 1.0));
    let width = |size: f64| lay(&Case::new("a", &[at_chars(0, 1)]).style(|s| s.size = size)).pieces[0].width;
    assert_eq!((width(two(25) + 8.0), width(two(26) + 0.25)), (two(24) + 4.0, two(25)));
    let mut big = Case::new("a", &[at_chars(0, 1)]).style(|s| s.size = 2.0f64.powi(90));
    big.adjust = two(50);
    assert_eq!(lay(&big).runs[0].size, two(96));
    // 字の幅 5 と字の間。単精度に丸めてから切り上げるか、そのままか
    let width = |v: f64| lay(&Case::new("a", &[at_chars(0, 1)]).style(|s| s.letter_spacing = v - 5.0)).pieces[0].width;
    assert_eq!((width(two(25) - 3.0), width(two(25) + 1.0)), (two(25) - 4.0, two(25) + 1.0));
    // f32 であふれる送りは、丸めずに使う（字の間 2⁹⁰ × 倍率 2⁵⁰ の 2 字）
    let mut far = Case::new("aa", &[at_chars(0, 2)]).style(|s| s.letter_spacing = 2.0f64.powi(90));
    far.scale = two(50);
    assert_eq!(lay(&far).pieces[0].width, two(91));
    let scale = |v: f64| {
        let mut c = Case::new("a", &[at_chars(0, 1)]);
        c.scale = v;
        lay(&c).runs[0].scale
    };
    assert_eq!([two(60), two(61), two(-60), two(-61), -1.0].map(scale), [two(60), 1.0, two(-60), 1.0, 1.0]);
    assert_eq!([1.0 + 4.2e-8, 1.0 - 4.2e-8].map(scale), [1.0; 2]);
    assert!([1.0 + 4.4e-8, 1.0 - 4.4e-8].iter().all(|&v| scale(v) == v));
    // 始めが v・幅 5 のかけら
    let at = |v: f64| {
        let e = at_chars(0, 1).dx(Box::leak(Box::new([v]))).length(10.0, LengthFit::SpacingAndGlyphs);
        lay(&Case::new("a", &[e])).pieces[0].stretch
    };
    assert_eq!((at(5.0 * two(29) * 0.99), at(5.0 * two(29) * 1.01)), (2.0, 1.0));
}

/// 1 字ずつ回って寄せて広げる、いちばん重い形では、手間の見積もりの余りは 1 字あたり 2 度の書き直しより小さい。
#[test]
fn the_estimate_is_tight() {
    let n = 2049u32;
    let text: &'static str = Box::leak("a".repeat(n as usize).into_boxed_str());
    let one = |from| at_chars(from, n).rotate(&[1.0]).length(100.0, LengthFit::Spacing).anchor(ChunkAnchor::End);
    for spans in [vec![one(0)], (0..n).map(one).collect()] {
        let slack = lay(&Case::new(text, &spans)).slack;
        assert!(slack < 2 * u64::from(n) * cost::LENGTH_STEP, "{slack}");
    }
}

/// 字形の伸びる段と、伸びない段か無いものにする段が交互の深い入れ子でも、手間は見積もりの内（段の数は、それらをまたいで数える。[`lay`] が
/// 確かめる）。
#[test]
fn mixed_nests_stay_within_the_estimate() {
    let text: &'static str = Box::leak("a".repeat(402).into_boxed_str());
    // 倍率が 2⁶⁰ を超える長さは、書いていないのと同じ
    for (between, length) in [(LengthFit::Spacing, 500.0), (LengthFit::SpacingAndGlyphs, 1e300)] {
        let spans: Vec<At> = (0..400)
            .map(|i| {
                let span = at_chars(i, 402).dx(&[1.0]);
                let own = 500.0 + f64::from(i % 3);
                if i % 2 == 0 { span.length(length, between) } else { span.length(own, LengthFit::SpacingAndGlyphs) }
            })
            .collect();
        lay(&Case::new(text, &spans));
    }
}

/// 段の数は、子のうちいちばん深いもので数える：深い子のあとに浅い子が並んでも、手間は見積もりの内（[`lay`] が確かめる）。
#[test]
fn shallow_siblings_do_not_hide_the_depth() {
    let (levels, n) = (400u32, 402u32);
    let text: &'static str = Box::leak("a".repeat(n as usize).into_boxed_str());
    let fit = |s: At| s.dx(&[1.0]).length(500.0, LengthFit::SpacingAndGlyphs);
    let outer = (0..levels).map(|k| fit(at_chars(0, n - k)));
    let leaves = (0..levels).rev().map(|k| fit(at_chars(n - k - 1, n - k)));
    let mut c = Case::new(text, &outer.chain(leaves).collect::<Vec<_>>());
    c.nodes = (0..n).collect();
    lay(&c);
}

/// 16 段より外の近似でも、1 つ目のかけらの端は、外の `spacing` で残りと別に動く。中のかけらに幅がなければ、近似は正確なので、段を重ねても 1 段と同じ。
#[test]
fn deep_stretches_keep_the_first_piece_apart() {
    let glyphs: Glyphs = (0..5).map(|i| (i, if i < 3 { 0 } else { 500 }, [0, 0])).collect();
    let heads = |levels: u32| {
        let deep = (0..levels).map(|i| at_chars(0, 3).length(40.0 + f64::from(i), LengthFit::SpacingAndGlyphs));
        let outer = [
            at_chars(0, 5).dx(&[7.0, 10.0, 10.0]).length(500.0, LengthFit::SpacingAndGlyphs),
            at_chars(0, 5).length(300.0, LengthFit::Spacing),
            at_chars(0, 4).length(200.0, LengthFit::Spacing),
        ];
        let spans: Vec<At> = outer.into_iter().chain(deep).collect();
        lay(&Case::new("abcde", &spans).glyphs(&glyphs)).heads()
    };
    let (one, many) = (heads(1), heads(20));
    assert!(one.iter().zip(&many).all(|(a, b)| a.0 == b.0 && (a.1 - b.1).abs() < 1e-9), "{one:?}\n{many:?}");
}

/// 16 段より外の近似でも、合字の途中の字の見えない位置（`dx` の和）も一緒に広がり、塊の右の端を決める。
#[test]
fn deep_stretches_carry_the_hidden_places() {
    let heads = |levels: u32| {
        let inner = |v: f64| at_chars(0, 3).length(v, LengthFit::SpacingAndGlyphs).anchor(ChunkAnchor::End);
        let deep = (0..levels).map(|i| inner(100.0 + f64::from(i % 3)));
        let text = at_chars(0, 5).dx(&[0.0, 0.0, 40.0, -60.0]);
        let spans: Vec<At> = [text, inner(90.0)].into_iter().chain(deep).collect();
        lay(&Case::new("abcde", &spans).glyphs(&[(0, 0, [0, 0]), (3, 500, [0, 0]), (4, 500, [0, 0])])).heads()
    };
    for levels in [1, 20] {
        let h = heads(levels);
        assert!((h[0].1 + 90.0).abs() < 1e-9 && (h[1].1 + 60.0).abs() < 1e-9, "{levels}：{h:?}");
    }
}

/// `spacingAndGlyphs` の入れ子は、16 段より外では、内側の端が同じ割合で動くとみなす（版に入る近似）。
#[test]
fn deep_stretches_approximate_the_inner_ends() {
    let ends = |levels: u32| {
        let text: &'static str = Box::leak("a".repeat(levels as usize + 1).into_boxed_str());
        let spans: Vec<At> = (0..levels)
            .map(|i| at_chars(i, levels + 1).dx(&[1.0]).length(40.0 + f64::from(i % 3), LengthFit::SpacingAndGlyphs))
            .collect();
        let l = lay(&Case::new(text, &spans));
        let p = l.pieces.last().unwrap();
        (p.x, p.x + p.stretch * p.width)
    };
    let near = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9;
    // 16 段は、かけらを段ごとに全部動かす計算と同じ。20 段の、近似しない答えは (13.6912, 54.6912)
    assert!(near(ends(16), (14.095_481_344_336, 54.095_481_344_336)), "{:?}", ends(16));
    assert!(near(ends(20), (22.874_060_282_191, 63.874_060_282_191)), "{:?}", ends(20));
}

/// 近似でも、内側の要素の 1 つ目のかけらは、その要素が外側の要素の頭から始まるときだけ、外側の 1 つ目のかけらになる。中のかけらに幅がなければ近似は
/// 正確なので、段を重ねても 1 段と同じ。
#[test]
fn deep_stretches_know_where_the_inner_one_starts() {
    let glyphs: Glyphs = (0..4).map(|i| (i, if i < 3 { 0 } else { 500 }, [0, 0])).collect();
    let heads = |levels: u32| {
        let wide = |a, b, v| at_chars(a, b).length(v, LengthFit::SpacingAndGlyphs);
        let deep = (0..levels).map(|i| wide(1, 3, 12.0 + f64::from(i % 3)));
        let outer = [
            wide(0, 4, 90.0).dx(&[1.0, -6.0, 8.0, 4.0]),
            at_chars(0, 4).length(70.0, LengthFit::Spacing),
            wide(0, 3, 50.0),
        ];
        let spans: Vec<At> = outer.into_iter().chain(deep).collect();
        lay(&Case::new("abcd", &spans).glyphs(&glyphs)).heads()
    };
    let (one, many) = (heads(1), heads(19));
    assert!(one.iter().zip(&many).all(|(a, b)| a.0 == b.0 && (a.1 - b.1).abs() < 1e-9), "{one:?}\n{many:?}");
}

/// 払う手間の値（払い忘れを見つける。式や入れ物の伸ばし方を変えたら書き直す）。
#[test]
fn spent_work_is_fixed() {
    let long: &'static str = Box::leak("abcde ".repeat(100).into_boxed_str());
    let work = |e: &[At]| lay(&Case::new(long, e)).work;
    let g = LengthFit::SpacingAndGlyphs;
    let all = [
        work(&[at_chars(0, 600)]),
        work(&[at_chars(0, 600).rotate(&[1.0])]),
        work(&[at_chars(0, 600), at_chars(0, 100).dx(&[1.0, 2.0]), at_chars(100, 200).dy(&[1.0])]),
        work(&[at_chars(0, 600).length(100.0, LengthFit::Spacing), at_chars(9, 90).rotate(&[1.0]).length(9.0, g)]),
    ];
    assert_eq!(all, [69028, 204488, 69572, 219902]);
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
    // `trak` の量と回数（減る並びも）
    for track in BAD.into_iter().chain([1.0, -12.25]) {
        for scale in [1.0, 1e30, 1e-30] {
            for counts in [[0, u32::MAX, 0, 5, 1], [u32::MAX; 5], [9, 7, 5, 3, 1]] {
                let counts = counts.map(|n| (true, n));
                let mut c = Case::new("ab cd", &[at_chars(0, 5).length(100.0, g), at_chars(2, 3).dx(&[1.0])]);
                (c.scale, c.nodes) = (scale, vec![0, 3]);
                let l = lay(&c.tracks(track, &counts));
                let ends = l.cells.iter().flat_map(|c| [c.from, c.to]);
                let all = ends
                    .chain(l.glyphs.iter().map(|g| g.x))
                    .chain(l.pieces.iter().flat_map(|p| [p.x, p.stretch, p.width]));
                assert!(all.into_iter().all(f64::is_finite), "{track} {scale} {counts:?}\n{l:?}");
            }
        }
    }
    // 数でない量は 0 とみなす
    let ends = |track: f64| {
        let c = Case::new("ab", &[at_chars(0, 2)]).tracks(track, &[(true, 0), (true, 1)]);
        lay(&c).cells.iter().map(|c| (c.from, c.to)).collect::<Vec<_>>()
    };
    assert_eq!((ends(f64::NAN), ends(0.0)), (vec![(0.0, 5.0), (5.0, 10.0)], vec![(0.0, 5.0), (5.0, 10.0)]));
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
        // 途中の端が有限でなくなると、端の値が 0 とみなされ、伸びが 1 のままになる
        let (first, last) = (&l.pieces[0], &l.pieces[l.pieces.len() - 1]);
        if fit == LengthFit::SpacingAndGlyphs {
            assert!(first.x == 0.0 && last.stretch > 0.0 && last.stretch < 1e-28, "{} {}", first.x, last.stretch);
        }
    }
}

/// 倍率の積が f64 の範囲を出る深さでも、動かし方の途中の値は頭打ちで止まる。
#[test]
fn deep_stretches_stay_finite() {
    // 段ごとに 2⁵⁰ 倍に伸ばす
    let spans: Vec<At> = (0..40)
        .map(|k| at_chars(0, 2).length(2f64.powi(50 * (40 - k)).min(1e300), LengthFit::SpacingAndGlyphs))
        .collect();
    let l = lay(&Case::new("ab", &spans));
    let far = 2f64.powi(96);
    let p = &l.pieces[0];
    assert!(p.x.abs() <= far && p.stretch > 1.0 && p.stretch <= far, "{} {}", p.x, p.stretch);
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
