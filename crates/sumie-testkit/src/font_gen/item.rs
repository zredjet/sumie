//! 組版の区切りと正規化（M5 の単位 H）の、試験の書体と試しの組。

use super::{FontBuilder, Os2, cmap, cmap12, english, name, os2, post};

/// 字 `chars` だけを持つ書体。字形の番号は並びの順に 1 から、送りは字形ごとに違う（1 em は 1,000）。
pub fn char_font(family: &str, style: &str, weight: u16, chars: &str) -> FontBuilder {
    char_font_with(family, style, weight, chars, Os2::default().selection, vec![])
}

/// [`char_font`] に、OS/2 の印と、`cmap` のほかの副表（前に置く）を足したもの。
pub fn char_font_with(
    family: &str,
    style: &str,
    weight: u16,
    chars: &str,
    selection: u16,
    mut tables: Vec<(u16, u16, Vec<u8>)>,
) -> FontBuilder {
    let mut all: Vec<[u32; 3]> = (1..).zip(chars.chars()).map(|(g, c)| [u32::from(c), u32::from(c), g]).collect();
    let metrics: Vec<(u16, i16)> = (0u16..).take(all.len() + 4).map(|g| (300 + 7 * (g % 100), 0)).collect();
    all.sort_unstable();
    tables.push((3, 10, cmap12(12, &all)));
    let postscript = format!("{}-{style}", family.replace(' ', ""));
    FontBuilder::new(1000, &metrics)
        .with_empty_outlines()
        .table(b"cmap", cmap(&tables))
        .table(b"name", name(&[english(1, family), english(2, style), english(6, &postscript)]))
        .table(b"OS/2", os2(&Os2 { weight, selection, x_height: 500, cap_height: 700, ..Os2::default() }))
        .table(b"post", post(0))
}
