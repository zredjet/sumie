//! SVG の `text` を、文字のたどり（`fuzzing::text_flows`。単位 S）で読み、組んで並べる照らしの口（`fuzzing::text_cells`）に渡す
//! （`layout-diff` の sumie の側）。Chrome に渡すのと同じ SVG から始めるので、空白のまとめ・値の受け継ぎ・組版・並べ方を通しで照らせる。

use sumie::fuzzing::{
    CellsDone, FlowPart, FontQuery, FontSlope, InkGlyph, ItemSpan, ItemValues, TextCase, TextCell, TextElement,
    text_cells, text_flows, text_ink,
};
use sumie::{FontSet, StyleDefaults};

/// 書体の指定と、組みに効く値。
#[derive(Debug, Clone, Default)]
pub struct Setting {
    /// 名前と、引用符つきか
    pub families: Vec<(String, bool)>,
    pub language: String,
    pub weight: f64,
    pub stretch: f64,
    pub italic: bool,
    /// `oblique` の角度
    pub oblique: Option<f64>,
    pub caps: u8,
    pub trim: u8,
    pub features: Vec<([u8; 4], u32)>,
    pub axes: Vec<([u8; 4], f64)>,
    pub synthesis: [bool; 3],
    pub values: ItemValues,
}

/// 要素 1 つ：字の範囲と、位置の指定と、値。
#[derive(Debug, Clone, Default)]
pub struct Span {
    pub from: u32,
    pub to: u32,
    /// `x`・`y`・`dx`・`dy`・`rotate`
    pub lists: [Vec<f64>; 5],
    /// `textLength`（0 は、書いていないか、効かない）
    pub length: f64,
    pub glyphs: bool,
    pub size: f64,
    pub letter: f64,
    pub word: f64,
    /// 0 start・1 middle・2 end
    pub anchor: u8,
    /// 空白の残し方：0 まとめる・1 `pre`・2 `pre-wrap` か `break-spaces`
    pub keeps: u8,
    /// `direction: rtl` か・`unicode-bidi` の番号（箱のない要素では 0）・親の要素の番号
    pub rtl: bool,
    pub bidi: u8,
    pub parent: u32,
    pub boxless: bool,
    pub set: Setting,
}

/// `text` 1 つを、空白をまとめた字の並びと要素の並びにしたもの。
#[derive(Debug, Clone, Default)]
pub struct Walked {
    pub chars: Vec<char>,
    /// 字の要素の番号
    pub owners: Vec<u32>,
    /// 文字の節の頭の字
    pub nodes: Vec<u32>,
    pub spans: Vec<Span>,
    /// まだ描かない機能か、解けない長さがある
    pub odd: Option<String>,
}

/// CSS の並びを `,` で分ける（引用符の中は分けない）。値と、引用符つきか。
fn parts(v: &str) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    let (mut now, mut quote, mut quoted, mut end) = (String::new(), None, false, 0);
    for c in v.chars().chain([',']) {
        match (quote, c) {
            (Some(q), _) if c == q => (quote, end) = (None, now.len()),
            (Some(_), _) => now.push(c),
            (None, '"' | '\'') => (quote, quoted, now) = (Some(c), true, now.trim_start().to_string()),
            (None, ',') => {
                let name = now.split_ascii_whitespace().collect::<Vec<_>>().join(" ");
                // 引用符の後ろの空白は、名前に入らない
                if quoted && now[end..].trim().is_empty() {
                    now.truncate(end);
                }
                if quoted || !name.is_empty() {
                    out.push((if quoted { std::mem::take(&mut now) } else { name }, quoted));
                }
                (now, quoted) = (String::new(), false);
            }
            (None, _) => now.push(c),
        }
    }
    out
}

/// `"名前" 値` の並び（`font-feature-settings`・`font-variation-settings`）。値がなければ `none`。
fn tagged(v: &str) -> Result<Vec<([u8; 4], f64)>, String> {
    let mut out = Vec::new();
    for (one, quoted) in parts(v) {
        if !quoted && one == "normal" {
            continue;
        }
        let bad = || format!("読めない札 {one}");
        let (tag, value) = one.split_at_checked(4).ok_or_else(bad)?;
        let value = match value.trim() {
            "" | "on" => 1.0,
            "off" => 0.0,
            n => n.parse().map_err(|_| bad())?,
        };
        out.push((tag.as_bytes().try_into().map_err(|_| bad())?, value));
    }
    Ok(out)
}

/// `font-variant` の値（単位 S の番号）を、組版の印（`text::input::variants` のビット）にする。
fn variant_bits(ligatures: u32, numeric: u32, east_asian: u32, position: u32) -> u32 {
    // 合字の 4 組（ふつう・任意・昔・前後）は 2 ビットずつで、1 が入れる・2 が切る。印も同じ並び
    let mut out = ligatures & 0xff;
    let mut set = |on: bool, bit: u32| out |= u32::from(on) << bit;
    set(numeric & 3 == 1, 8);
    set(numeric & 3 == 2, 9);
    set(numeric >> 2 & 3 == 1, 10);
    set(numeric >> 2 & 3 == 2, 11);
    set(numeric >> 4 & 3 == 1, 12);
    set(numeric >> 4 & 3 == 2, 13);
    set(numeric >> 6 & 1 == 1, 14);
    set(numeric >> 7 & 1 == 1, 15);
    if let Some(form) = (east_asian & 7).checked_sub(1) {
        set(true, 16 + form);
    }
    set(east_asian >> 3 & 3 == 1, 22);
    set(east_asian >> 3 & 3 == 2, 23);
    set(east_asian >> 5 & 1 == 1, 24);
    set(position == 1, 25);
    set(position == 2, 26);
    out
}

/// 直前の要素の値を 1 つ入れる。
fn put_value(s: &mut Span, more: &mut [u32; 4], name: &str, v: f64) {
    let set = &mut s.set;
    let small = v as u8;
    match name {
        "font-size" => s.size = v,
        "letter-spacing" => s.letter = v,
        "word-spacing" => s.word = v,
        "anchor" => s.anchor = small,
        // 残す（1）で、行の途中で折れる書き方（2）か
        "space" => s.keeps = u8::from(v == 1.0),
        "rtl" => s.rtl = v != 0.0,
        "bidi" if !s.boxless => s.bidi = small,
        "wrap" => s.keeps *= if v == 2.0 { 2 } else { 1 },
        "font-weight" => set.weight = v,
        "font-stretch" => set.stretch = v,
        "slant" => (set.italic, set.oblique) = (v == 1.0, (v == 2.0).then_some(0.0)),
        "angle" => set.oblique = set.oblique.map(|_| v),
        "adjust" => set.values.adjust.1 = v,
        "adjust-metric" => set.values.adjust.0 = small,
        "adjust-from" if v != 0.0 => set.values.adjust.1 = -1.0,
        "caps" => set.caps = small,
        "ligatures" => more[0] = v as u32,
        "numeric" => more[1] = v as u32,
        "east-asian" => more[2] = v as u32,
        "position" => {
            more[3] = v as u32;
            set.values.variants = variant_bits(more[0], more[1], more[2], more[3]);
        }
        "synth-weight" => set.synthesis[0] = v != 0.0,
        "synth-style" => set.synthesis[1] = v != 0.0,
        "synth-caps" => set.synthesis[2] = v != 0.0,
        "optical" => set.values.fixed_optical = v == 0.0,
        "kerning" => set.values.kerning = small,
        "trim" => set.trim = small,
        "rendering" => set.values.rendering = small,
        _ => {}
    }
}

/// SVG の中の、描く `text` のすべて（文書の順）。文字の既定の大きさは 16（ブラウザーと同じ）。
pub fn read_texts(svg: &str) -> Result<Vec<Walked>, String> {
    let mut opts = sumie::ParseOptions::DEFAULT;
    opts.style.font_size = 16.0;
    let doc = sumie::parse(svg.as_bytes(), &opts, &sumie::Never).map_err(|e| format!("{e:?}"))?;
    let mut out: Vec<Walked> = Vec::new();
    let (mut more, mut bad) = ([0; 4], None);
    text_flows(&doc, &mut |p| {
        if matches!(p, FlowPart::Text { .. }) {
            out.push(Walked::default());
        }
        let Some(w) = out.last_mut() else { return };
        match p {
            FlowPart::Text { .. } => {}
            FlowPart::Elem { parent, from, to, x, y, dx, dy, rotate, text_length: length, glyphs, boxless, .. } => {
                let lists = [x, y, dx, dy, rotate].map(<[f64]>::to_vec);
                let parent = parent.unwrap_or(0);
                w.spans.push(Span { from, to, lists, length, glyphs, parent, boxless, ..Span::default() });
            }
            FlowPart::Value { name, value } => {
                if let Some(s) = w.spans.last_mut() {
                    put_value(s, &mut more, name, value);
                }
            }
            FlowPart::Raw { name, value } => {
                let (Some(s), v) = (w.spans.last_mut(), String::from_utf8_lossy(value)) else { return };
                match name {
                    "family" => s.set.families = parts(&v),
                    "lang" => s.set.language = v.into_owned(),
                    "features" | "variations" => match tagged(&v) {
                        Ok(v) if name == "features" => {
                            s.set.features = v.into_iter().map(|(tag, v)| (tag, v as u32)).collect();
                        }
                        Ok(v) => s.set.axes = v,
                        Err(e) => bad = Some(e),
                    },
                    _ => {}
                }
            }
            FlowPart::Char { c, elem, first } => {
                if first {
                    w.nodes.push(w.chars.len() as u32);
                }
                w.chars.push(c);
                w.owners.push(elem);
            }
            // 右から左の並びは、断る前に、この照らしで確かめる
            FlowPart::Later { what: sumie::Later::Direction, .. } => {}
            FlowPart::Later { what, .. } => w.odd = Some(format!("{what:?}")),
            FlowPart::Unsure => w.odd = Some("解けない長さ".into()),
        }
    })
    .map_err(|e| format!("{e:?}"))?;
    bad.map_or(Ok(out), Err)
}

/// 組んで並べた、まとまりごとの答え。`nudges` は、送りを少しだけ変えるまとまり。字形とまとまりの順が崩れていれば誤り。
pub fn lay_text(
    fonts: &FontSet,
    defaults: &StyleDefaults<'_>,
    w: &Walked,
    linear: [f64; 4],
    nudges: &[(u32, f64)],
) -> Result<Vec<TextCell>, String> {
    let mut out = Vec::new();
    with_case(defaults, w, linear, nudges, |case| text_cells(fonts, defaults, case, &mut |c| out.push(c)))?;
    Ok(out)
}

/// 組んで並べた字形を、置いた順に渡す（描く輪郭と変形）。字形とまとまりの順が崩れていれば誤り。
pub fn ink_text(
    fonts: &FontSet,
    defaults: &StyleDefaults<'_>,
    w: &Walked,
    linear: [f64; 4],
    out: &mut dyn FnMut(&InkGlyph<'_>),
) -> Result<(), String> {
    with_case(defaults, w, linear, &[], |case| text_ink(fonts, defaults, case, out))
}

/// 文の、組みと並べ方の入力を作って回す。
fn with_case(
    defaults: &StyleDefaults<'_>,
    w: &Walked,
    linear: [f64; 4],
    nudges: &[(u32, f64)],
    run: impl FnOnce(&TextCase<'_>) -> Result<CellsDone, sumie::Error>,
) -> Result<(), String> {
    let spans: Vec<TextElement<'_>> = w
        .spans
        .iter()
        .map(|s| TextElement {
            chars: [s.from, s.to],
            lists: s.lists.each_ref().map(Vec::as_slice),
            length: s.length,
            stretch: s.glyphs,
            anchor: s.anchor,
            keeps: s.keeps,
            size: s.size,
            letter: s.letter,
            word: s.word,
            rtl: s.rtl,
            bidi: s.bidi,
            parent: s.parent,
        })
        .collect();
    let names: Vec<Vec<(&str, bool)>> =
        w.spans.iter().map(|s| s.set.families.iter().map(|(n, q)| (n.as_str(), *q)).collect()).collect();
    let usual = [(defaults.font_family, false)];
    let looks: Vec<ItemSpan<'_>> = w
        .spans
        .iter()
        .zip(&names)
        .map(|(Span { set, .. }, names)| ItemSpan {
            font: FontQuery {
                families: if names.is_empty() { &usual } else { names },
                weight: set.weight,
                stretch: set.stretch,
                slope: match set.oblique {
                    Some(angle) => FontSlope::Oblique(angle),
                    None if set.italic => FontSlope::Italic,
                    None => FontSlope::Normal,
                },
                language: &set.language,
                text: &[],
            },
            caps: set.caps,
            trim: set.trim,
            features: &set.features,
            proportional: false,
            axes: &set.axes,
            spacing: 0.0,
            synthesis: set.synthesis,
            placed: &[],
            apart: &[],
            turned: &[],
            seams: &[],
            values: set.values,
        })
        .collect();
    let case =
        TextCase { chars: &w.chars, owners: &w.owners, nodes: &w.nodes, spans: &spans, looks: &looks, linear, nudges };
    match run(&case) {
        Ok(done) if done.drawn => Ok(()),
        Ok(_) => Err("並べた字形とまとまりの順が合わない".into()),
        Err(e) => Err(format!("{e:?}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_read_as_written() {
        let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\"><text x=\"1 2\" font-size=\"20\" xml:lang=\"ja\" \
                   style=\"font-family:'A, B' , Noto  Sans,serif;font-feature-settings:'kern' off,'ss01' 2;\
                   font-variation-settings:'wght' 550.5;font-variant-numeric:oldstyle-nums tabular-nums slashed-zero;\
                   font-variant-ligatures:no-common-ligatures;font-kerning:none;text-spacing-trim:space-all;\
                   font-size-adjust:cap-height 0.7;font-variant-caps:small-caps;font-style:oblique 10deg;\
                   font-variant-position:super;font-synthesis:style;white-space:pre-wrap\"> a\
                   <tspan dy=\"3\" textLength=\"40\" text-anchor=\"end\" letter-spacing=\"2\">b c</tspan></text></svg>";
        let all = read_texts(svg).unwrap();
        let w = &all[0];
        assert_eq!((all.len(), w.chars.iter().collect::<String>().as_str()), (1, " ab c"));
        assert_eq!((&w.owners[..], &w.nodes[..]), (&[0, 0, 1, 1, 1][..], &[0, 2][..]));
        let (a, b) = (&w.spans[0], &w.spans[1]);
        assert_eq!((a.from, a.to, b.from, b.to), (0, 5, 2, 5));
        assert_eq!((&a.lists[0][..], &b.lists[3][..], b.length), (&[1.0, 2.0][..], &[3.0][..], 40.0));
        assert_eq!((b.size, b.letter, b.anchor, b.keeps), (20.0, 2.0, 2, 2));
        let s = &b.set;
        let names: Vec<_> = s.families.iter().map(|(n, q)| (n.as_str(), *q)).collect();
        assert_eq!(names, [("A, B", true), ("Noto Sans", false), ("serif", false)]);
        assert_eq!((s.language.as_str(), &s.features[..]), ("ja", &[(*b"kern", 0), (*b"ss01", 2)][..]));
        assert_eq!((&s.axes[..], s.oblique), (&[(*b"wght", 550.5)][..], Some(10.0)));
        assert_eq!((s.caps, s.trim, s.synthesis), (1, 1, [false, true, false]));
        let v = s.values;
        assert_eq!((v.kerning, v.adjust), (2, (2, 0.7)));
        // 合字を切る（1）・昔の数字（9）・等幅の数字（11）・斜線の 0（15）・上つき（26）
        assert_eq!(v.variants, 1 << 1 | 1 << 9 | 1 << 11 | 1 << 15 | 1 << 26);
    }
}
