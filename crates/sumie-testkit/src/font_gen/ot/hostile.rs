//! ファズの種と、頭打ちに当てる重い表（1 → 多の重ね・互いを呼ぶ文脈・同じ大きな並びを指す多数の feature と可変の条件・筆記体の
//! つなぎと記号の長い鎖・長い規則の並び）。

use super::random::{self, ALL, CHARS, Want};
use super::{
    Anchor, Classes, Cover, GdefSpec, LangSys, LayoutSpec, Lookup, Rule, Script, Spec, Sub, Value, VariationRow,
    lettered,
};
use crate::chacha::ChaCha;
use crate::font_gen::{FontBuilder, fvar};

/// ファズの入力の終わりの、字の並びと求めを決めるバイトの数（前が書体のファイル）。
pub const TAIL: usize = 20;

/// ファズの対象 `shape_ot` の種：型ごとの乱数の表と、小さくした爆弾。
pub fn seeds() -> Vec<(String, Vec<u8>)> {
    let tail = |r: &mut ChaCha| (0..TAIL).map(|_| r.below(256) as u8).collect::<Vec<u8>>();
    let one = |gsub, gpos, kern| Want { gsub, gpos, kern, varied: true };
    let kinds: [(&str, Want<'_>); 15] = [
        ("single", one(&[1], &[1], false)),
        ("multiple", one(&[2], &[4], false)),
        ("alternate", one(&[3], &[], false)),
        ("ligature", one(&[2, 4], &[5], false)),
        ("context", one(&[1, 2, 5], &[], false)),
        ("chained", one(&[1, 4, 6], &[], false)),
        ("reverse", one(&[8], &[], false)),
        ("pair", one(&[], &[2], true)),
        ("cursive", one(&[], &[3], false)),
        ("mark-ligature", one(&[4], &[4, 5, 6], false)),
        ("position-context", one(&[], &[1, 2, 7], false)),
        ("position-chained", one(&[], &[1, 4, 8], false)),
        ("kern", one(&[], &[], true)),
        ("all-1", ALL),
        ("all-2", ALL),
    ];
    let mut out: Vec<(String, Vec<u8>)> = kinds
        .iter()
        .enumerate()
        .map(|(k, (name, want))| {
            let mut r = ChaCha::from_u64(0x0710 + k as u64);
            let spec = random::spec(&mut r, want);
            let mut file = random::font(&spec).build();
            file.extend(tail(&mut r));
            (name.to_string(), file)
        })
        .collect();
    let mut r = ChaCha::from_u64(0x0720);
    for (name, font, _) in bombs(8) {
        let mut file = font.build();
        file.extend(tail(&mut r));
        out.push((format!("bomb-{name}"), file));
    }
    out
}

/// 爆弾 1 つ：名前・書体・それを当てる字の並び。
pub type Bomb = (&'static str, FontBuilder, String);

/// 頭打ちに当てる表。`size` は表の大きさの目安（8 で小さく、1,000 で 1 つが数 MB）。
pub fn bombs(size: u16) -> Vec<Bomb> {
    let every = |n: u16| (0..n).collect::<Vec<u16>>();
    let covers = |g: &[u16]| g.iter().map(|&g| Cover::of(&[g])).collect::<Vec<_>>();
    let gsub =
        |on: Vec<u16>, lookups| Spec { gsub: Some(LayoutSpec::simple(&[(*b"liga", on)], lookups)), ..Spec::default() };
    let gpos = |on: Vec<u16>, lookups| Spec {
        gdef: Some(GdefSpec { classes: Some(Classes::of(&[(3, 3), (4, 3)])), ..GdefSpec::default() }),
        gpos: Some(LayoutSpec::simple(&[(*b"mark", on)], lookups)),
        ..Spec::default()
    };
    let text = |s: &str| s.repeat(usize::from(size).min(200) * 8 / s.chars().count());
    let mut out = Vec::new();
    let mut put = |name, spec: Spec, text: String| out.push((name, spec.tables(lettered(&CHARS, 16)), text));

    let double = Lookup::new(2, vec![Sub::Lists(vec![(1, vec![1, 1])])]);
    let n = size.min(400);
    put("doubling", gsub(every(n), vec![double.clone(); usize::from(n)]), text("a"));

    // 増やす lookup を文脈の中から何度も呼ぶ
    let records = |to: &[u16]| to.iter().map(|&l| (0, l)).collect::<Vec<_>>();
    let call = |to: &[u16]| Lookup::new(5, vec![Sub::Covers([vec![], covers(&[1]), vec![]], records(to))]);
    put("nested-doubling", gsub(vec![0], vec![call(&[1; 70]), double]), text("ab"));

    put("mutual", gsub(vec![0, 1], vec![call(&[1, 1, 1]), call(&[0, 0, 0])]), text("ab"));

    // どの feature も同じ大きな並びを指し、可変の条件の行が何度も差し替える
    let tags: Vec<[u8; 4]> = [b"ccmp", b"kern", b"liga", b"rvrn", b"ss01", b"ss02"].map(|t| *t).to_vec();
    let many: Vec<([u8; 4], Vec<u16>)> =
        tags.iter().map(|&t| (t, (0..size.saturating_mul(4)).map(|k| k % 2).collect())).collect();
    let mut table = LayoutSpec::simple(&many, vec![Lookup::new(1, vec![Sub::Single(vec![(1, 2)])]); 2]);
    let row = |k: u16| VariationRow {
        conditions: vec![(0, -16384, 16384), (1, i16::try_from(k).unwrap_or(0) + 1, 0)],
        swaps: vec![(0, vec![1])],
    };
    table.variations = (0..size).map(row).collect();
    let axes = [*b"AAAA", *b"BBBB"].map(|t| (t, [-1 << 16, 0, 1 << 16]));
    let spec = Spec { gsub: Some(table.clone()), gpos: Some(table), ..Spec::default() };
    out.push(("shared-features", spec.tables(lettered(&CHARS, 16)).table(b"fvar", fvar(&axes, &[])), text("ab")));
    let mut put = |name, spec: Spec, text: String| out.push((name, spec.tables(lettered(&CHARS, 16)), text));

    // 文字の種類と言語の一覧が長い
    let long = LangSys { required: None, features: (0..size.saturating_mul(17)).map(|_| 0).collect() };
    let script = Script { tag: *b"DFLT", default: Some(long), langs: Vec::new() };
    let features = vec![(*b"liga", vec![0])];
    let lookups = vec![Lookup::new(1, vec![Sub::Single(vec![(1, 2)])])];
    let repeated = LayoutSpec { scripts: vec![script], features, lookups, variations: Vec::new() };
    put("repeated-feature", Spec { gsub: Some(repeated), ..Spec::default() }, text("ab"));

    // 向きが行き来するつなぎ：結びの根が、並びの端から端へ何度も移る
    let points = |g: u16| (g, Some(Anchor::new(1, 2)), Some(Anchor::new(30, 40)));
    let cursive = |flag| Lookup { flag, ..Lookup::new(3, vec![Sub::Cursive(vec![points(1), points(2)])]) };
    let swing: Vec<Lookup> = (0..n).map(|k| cursive(k % 2)).collect();
    put("cursive-swing", gpos(every(n), swing), text("ab"));

    // 記号の長い並び：どの記号も、頭の基本の字形までさかのぼる。型 6 はすぐ前の記号に連なる
    let marks = |g: u16| (g, 0, Anchor::new(1, 1));
    let base = Sub::Marks(1, vec![marks(3), marks(4)], vec![(1, vec![Some(Anchor::new(5, 5))])]);
    let stack = Sub::Marks(1, vec![marks(3), marks(4)], vec![(3, vec![Some(Anchor::new(5, 5))]), (4, vec![None])]);
    let chain: Vec<Lookup> = (0..n)
        .map(|k| if k % 2 == 0 { Lookup::new(4, vec![base.clone()]) } else { Lookup::new(6, vec![stack.clone()]) })
        .collect();
    put("mark-chain", gpos(every(n), chain), format!("a{}", text("c")));

    // 終わりの 1 字形だけが合わない規則の並びと、当たらない中身の並び
    let ahead: Vec<u16> = vec![1; usize::from(size)];
    let rule = Rule { back: vec![], input: vec![1], ahead: [ahead, vec![9]].concat(), records: vec![(0, 0)] };
    let rules = vec![rule; usize::from(size.min(100))];
    put("long-rules", gsub(vec![0], vec![Lookup::new(6, vec![Sub::Glyphs(vec![(1, rules)])])]), text("a"));
    let nothing = Lookup { extended: true, ..Lookup::new(1, vec![Sub::Single(vec![(15, 1)]); usize::from(size)]) };
    let k = size.div_ceil(25);
    put("many-subtables", gsub(every(k), vec![nothing; usize::from(k)]), "a".repeat(40));

    // 間の字形をすべて飛ばして探す組
    let pair = Sub::Pairs([4, 0], vec![(1, vec![(2, Value::advance(1), Value::default())])]);
    let far = Lookup { flag: 8, ..Lookup::new(2, vec![pair]) };
    put("far-pairs", gpos(every(n), vec![far; usize::from(n)]), format!("a{}b", text("c")));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_unique_and_files_are_small() {
        let seeds = seeds();
        let mut names: Vec<&String> = seeds.iter().map(|s| &s.0).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), seeds.len());
        assert!(seeds.iter().all(|s| s.1.len() < 8192 && s.1.len() > TAIL));
    }
}
