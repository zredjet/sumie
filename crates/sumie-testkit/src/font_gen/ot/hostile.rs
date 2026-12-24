//! ファズの種と、頭打ちに当てる重い表（1 → 多の重ね・互いを呼ぶ文脈・同じ大きな並びを指す多数の feature と可変の条件・筆記体の
//! つなぎと記号の長い鎖・長い規則の並び・深い入れ子の底での増え・長い合字）。

use super::random::{self, ALL, CHARS, GLYPHS, Want};
use super::{
    Anchor, Classes, Cover, GdefSpec, KernPairs, LangSys, LayoutSpec, Lookup, Rule, Script, Spec, Sub, Value,
    VariationRow, lettered,
};
use crate::chacha::ChaCha;
use crate::font_gen::{FontBuilder, VarData, fvar, var_store};

/// ファズの入力の終わりの、字の並びと求めを決めるバイトの数（前が書体のファイル）。
pub const TAIL: usize = 20;

/// 表と lookup の型（0 は、どの型でも）。
pub type Part = ([u8; 4], u16);

/// 型ごとの乱数の表の、名前・作るもの・結果に効くはずのもの。
pub const KINDS: [(&str, Want<'static>, &[Part]); 20] = {
    const fn one(gsub: &'static [u16], gpos: &'static [u16], kern: bool) -> Want<'static> {
        Want { gsub, gpos, kern, varied: true, odd: false }
    }
    const TIDY: Want<'static> = Want { odd: false, ..ALL };
    const SUBST: [u8; 4] = *b"GSUB";
    const PLACE: [u8; 4] = *b"GPOS";
    [
        ("single", one(&[1], &[1], false), &[(SUBST, 1), (PLACE, 1)]),
        ("multiple", one(&[2], &[4], false), &[(SUBST, 2), (PLACE, 4)]),
        ("alternate", one(&[3], &[], false), &[(SUBST, 3)]),
        ("ligature", one(&[2, 4], &[5], false), &[(SUBST, 4), (PLACE, 5)]),
        ("context", one(&[1, 2, 5], &[], false), &[(SUBST, 5)]),
        ("chained", one(&[1, 4, 6], &[], false), &[(SUBST, 6)]),
        ("reverse", one(&[8], &[], false), &[(SUBST, 8)]),
        ("pair", one(&[], &[2], false), &[(PLACE, 2)]),
        ("cursive", one(&[], &[3], false), &[(PLACE, 3)]),
        ("mark", one(&[], &[4, 6], false), &[(PLACE, 4), (PLACE, 6)]),
        ("mark-ligature", one(&[4], &[4, 5, 6], false), &[(SUBST, 4), (PLACE, 5)]),
        ("position-context", one(&[], &[1, 2, 7], false), &[(PLACE, 7)]),
        ("position-chained", one(&[], &[1, 4, 8], false), &[(PLACE, 8)]),
        ("kern", one(&[], &[], true), &[(*b"kern", 0)]),
        ("substitution-kern", one(&[1, 2, 4], &[], true), &[(SUBST, 0), (*b"kern", 0)]),
        ("all-1", TIDY, &[(SUBST, 5), (PLACE, 8)]),
        ("all-2", TIDY, &[(SUBST, 6), (PLACE, 7)]),
        ("odd-1", ALL, &[(SUBST, 4), (PLACE, 2)]),
        ("odd-2", ALL, &[(SUBST, 1), (PLACE, 1)]),
        ("odd-kern", Want { odd: true, ..one(&[], &[], true) }, &[(*b"kern", 0)]),
    ]
};

/// 型ごとの乱数の表を持つ書体のファイルと、終わりのバイト。
pub fn random_file(r: &mut ChaCha, want: &Want<'_>) -> Vec<u8> {
    let mut file = random::font(&random::spec(r, want)).build();
    file.extend((0..TAIL).map(|_| r.below(256) as u8));
    file
}

/// 書体のファイル（終わりのバイトつき）で、挙げたものがどれも結果に効くか（その型の lookup だけを殺すと、結果が変わるか）。
pub type Works<'a> = &'a dyn Fn(&[u8], &[Part]) -> bool;

/// ファズの対象 `shape_ot` の種：型ごとの乱数の表と、小さくした爆弾。乱数の表は、`works` に合うまで引き直す。
pub fn seeds(works: Works<'_>) -> Vec<(String, Vec<u8>)> {
    let mut out: Vec<(String, Vec<u8>)> = KINDS
        .iter()
        .zip(0u64..)
        .map(|((name, want, parts), k)| {
            let mut r = ChaCha::from_u64(0x0710 + k);
            let file = (0..10_000).map(|_| random_file(&mut r, want)).find(|f| f.len() < 8192 && works(f, parts));
            (name.to_string(), file.unwrap_or_else(|| panic!("{name}：当たる表が引けない")))
        })
        .collect();
    for (name, size, text) in SMALL {
        let font = bombs(size).into_iter().find(|b| b.0 == name).expect("爆弾の名前").1;
        let mut file = font.build();
        file.extend(tail(text));
        out.push((format!("bomb-{name}"), file));
    }
    for (name, font, text, coord) in crafted() {
        let (mut file, mut tail) = (font.build(), tail(text));
        // 1 度だけ並べる。座標の頭のバイト
        (tail[11], tail[16]) = (0, coord);
        file.extend(tail);
        out.push((name.to_string(), file));
    }
    out
}

/// 結果に効くはずの型を挙げる、手作りの表（[`crafted`]）。
pub const CRAFTED: [(&str, &[Part]); 2] = [
    ("spent-kern", &[(*b"GSUB", 5)]),
    ("large-tables", &[(*b"GSUB", 1), (*b"GSUB", 5), (*b"GSUB", 6), (*b"GPOS", 2), (*b"GPOS", 4), (*b"GPOS", 6)]),
];

/// 乱数の表がめったに通らない道を通る、手作りの表：名前・書体・10 字・1 つ目の軸の座標（端の半分までの、上の 8 桁）。
pub fn crafted() -> Vec<(&'static str, FontBuilder, &'static str, u8)> {
    let gdef = |list: &[(u16, u16)]| GdefSpec { classes: Some(Classes::of(list)), ..GdefSpec::default() };
    let layout = |tag: &[u8; 4], lookups: Vec<Lookup>| {
        Some(LayoutSpec::simple(&[(*tag, (0..lookups.len() as u16).collect())], lookups))
    };
    let join = |flag, first, rest: &[u16], to| Lookup {
        flag,
        ..Lookup::new(4, vec![Sub::Ligatures(vec![(first, vec![(to, rest.to_vec())])])])
    };
    let split = |from, to: Vec<u16>| Lookup::new(2, vec![Sub::Lists(vec![(from, to)])]);
    let call = |g: u16, spot, to| Sub::Covers([vec![], vec![Cover::of(&[g])], vec![]], vec![(spot, to)]);
    let marks = || vec![(3, 0, Anchor::new(1, 2)), (4, 0, Anchor::new(3, 5)), (13, 0, Anchor::new(7, 11))];
    let points = |n: i16| (1..=n).map(|k| vec![Some(Anchor::new(100 * k, k))]).collect::<Vec<_>>();
    let parts = || Lookup::new(5, vec![Sub::MarkLigatures(1, marks(), vec![(10, points(2)), (11, points(5))])]);
    let classes = || Some(gdef(&[(1, 1), (2, 1), (3, 3), (4, 3), (5, 1), (6, 1), (10, 2), (11, 2), (13, 3)]));
    // a b → 10、10 e 10 → 11（記号の c と d は、もとの部分に付いたまま）
    let nested = || vec![join(8, 1, &[2], 10), join(8, 10, &[5, 10], 11)];
    let joined = |more: Vec<Lookup>| Spec {
        gdef: classes(),
        gsub: layout(b"liga", [nested(), more].concat()),
        gpos: layout(b"mark", vec![parts()]),
        ..Spec::default()
    };
    // つなぎの鎖の終わりの字に、記号を付ける
    let link = |g: u16| (g, Some(Anchor::new(1, 20)), Some(Anchor::new(30, 40)));
    let chain = Lookup::new(3, vec![Sub::Cursive(vec![link(1), link(2)])]);
    let on_chain = Lookup::new(4, vec![Sub::Marks(1, marks(), vec![(2, vec![Some(Anchor::new(9, 9))])])]);
    // 2 つ目の中身は、深すぎて当てない所でも見ない（見ると歩数が増える）
    let two = |to| Sub::Covers([vec![], vec![Cover::of(&[1]), Cover::of(&[2])], vec![]], vec![(0, to)]);
    let deep = |k: u16| Lookup::new(5, vec![call(1, 0, k + 1), two(k + 1)]);
    let single = Lookup::new(1, vec![Sub::Single(vec![(1, 2)])]);
    let mutual = |k: u16| Lookup::new(5, vec![Sub::Covers([vec![], vec![Cover::of(&[2])], vec![]], vec![(0, k); 3])]);
    let regions: Vec<Vec<[i16; 3]>> = (0..1100).map(|k| vec![[0, 1 + k, 1 << 14]]).collect();
    let rows = VarData { regions: vec![0, 7, 1099], words: 3, long: false, rows: vec![vec![100, -30, 200]] };
    let varied = Value { nums: [1, 0, 0, 0], vars: [Some((0, 0)), None, None, None] };
    let gsub = |lookups| Spec { gsub: layout(b"liga", lookups), ..Spec::default() };
    let large = large_tables();
    let axis = fvar(&[(*b"AAAA", [-1 << 16, 0, 1 << 16])], &[]);
    let fonts = [
        ("nested-joins", joined(vec![]), "acbdecadbc"),
        // 合字を飛ばす旗では、別の部分の記号もまとめる
        ("joined-marks", joined(vec![join(4, 3, &[4], 13)]), "acbdecadbc"),
        // 1 → 多で増えた字形と、間の記号を、合字にまとめる
        ("split-joins", joined(vec![split(6, vec![1, 3, 5]), join(8, 1, &[5, 2], 10)]), "fcbdfbcdab"),
        // 並びの頭の字形を消すと、次の字形とまとまりが 1 つになる
        ("deletions", gsub(vec![split(1, vec![]), split(2, vec![4, 5])]), "aabcabaacb"),
        (
            "mark-on-chain",
            Spec { gdef: classes(), gpos: layout(b"mark", vec![chain, on_chain]), ..Spec::default() },
            "abababcdac",
        ),
        // 1 つの記録で、場所の頭打ちを超えて増やす
        ("wide-growth", gsub(vec![Lookup::new(5, vec![call(1, 0, 1)]), split(1, vec![2; 100])]), "aabaabbbbb"),
        // 入れ子が 1 段だけ深すぎて、底の置き換えに届かない
        ("too-deep", gsub((0..65).map(deep).chain([single]).collect()), "ababababab"),
        // 歩数を使い切ったら、`kern` 表は当てない
        (
            "spent-kern",
            Spec { kern: vec![(1, KernPairs::Sorted(vec![(2, 2, 90)]))], ..gsub(vec![mutual(1), mutual(0)]) },
            "bbbbbbbbbb",
        ),
        ("large-tables", large, "fcbedaacda"),
        (
            "many-regions",
            Spec {
                gdef: Some(GdefSpec { store: Some(var_store(1, &regions, &[rows])), ..GdefSpec::default() }),
                gpos: layout(b"mark", vec![Lookup::new(1, vec![Sub::Value(Cover::of(&[1]), 0x11, varied)])]),
                ..Spec::default()
            },
            "abababcdac",
        ),
    ];
    let coord = |name| if name == "many-regions" { 0x40 } else { 0 };
    let build = |spec: Spec| spec.tables(lettered(&CHARS, GLYPHS)).table(b"fvar", axis.clone());
    fonts.into_iter().map(|(name, spec, text)| (name, build(spec), text, coord(name))).collect()
}

/// カバレッジ・分類・記号の組・組の値の表が、どれも 40 件より多い（2 分の探索の手間を払う）表。使うのは、どれも 1〜3 件。
fn large_tables() -> Spec {
    let pads = || (20..100u16).step_by(2);
    let wide = |g: u16| Cover::of(&[g].into_iter().chain(pads()).collect::<Vec<_>>());
    let ranged = |own: &[(u16, u16)]| Classes {
        list: own.iter().copied().chain(pads().map(|g| (g, 1 + g / 2 % 2))).collect(),
        ranges: true,
    };
    let single = |own: &[(u16, u16)]| {
        Lookup::new(1, vec![Sub::Single(own.iter().copied().chain(pads().map(|g| (g, g))).collect())])
    };
    let at = |k: i16| Anchor::new(k, 3 * k);
    let marks = |own: &[u16]| own.iter().copied().chain(pads()).map(|g| (g, 0, at(g as i16))).collect::<Vec<_>>();
    let bases = |own: u16| [own].into_iter().chain(pads()).map(|g| (g, vec![Some(at(100))])).collect::<Vec<_>>();
    let second = |own: u16, v: i16| {
        [own].into_iter().chain(pads()).map(|g| (g, Value::advance(v), Value::default())).collect::<Vec<_>>()
    };
    // f を a に。間の記号 c を分類で飛ばして a の後ろの b を、記号 d を組で飛ばして e の後ろの a を置き換える
    let rule = Rule { input: vec![2], records: vec![(1, 3)], ..Rule::default() };
    let by_class = Sub::Classes(
        wide(1),
        [Classes::default(), ranged(&[(1, 1), (2, 2)]), Classes::default()],
        vec![None, Some(vec![rule])],
    );
    let after = Sub::Covers([vec![wide(5)], vec![wide(1)], vec![]], vec![(0, 3)]);
    let gsub = vec![
        single(&[(6, 1)]),
        Lookup { flag: 0x200, ..Lookup::new(5, vec![by_class]) },
        Lookup { filter: Some(0), ..Lookup::new(6, vec![after]) },
        single(&[(1, 10), (2, 11)]),
    ];
    let rows = (0..3).map(|a| (0..3).map(|b| (Value::advance(5 * a + b), Value::default())).collect()).collect();
    let pairs = [
        Sub::Pairs([4, 0], vec![(1, second(11, 7))]),
        Sub::PairClasses([4, 0], wide(10), [ranged(&[(10, 2)]), ranged(&[(1, 1)])], rows),
    ];
    let gpos = vec![
        Lookup { flag: 8, ..Lookup::new(2, pairs.to_vec()) },
        Lookup::new(4, vec![Sub::Marks(1, marks(&[3, 4]), bases(1))]),
        Lookup::new(6, vec![Sub::Marks(1, marks(&[4]), bases(3))]),
    ];
    Spec {
        gdef: Some(GdefSpec {
            classes: Some(ranged(&[(1, 1), (2, 1), (3, 3), (4, 3), (5, 1), (6, 1)])),
            mark_classes: Some(ranged(&[(3, 1), (4, 2)])),
            mark_sets: Some(vec![wide(3)]),
            store: None,
        }),
        gsub: Some(LayoutSpec::simple(&[(*b"liga", vec![0, 1, 2])], gsub)),
        gpos: Some(LayoutSpec::simple(&[(*b"mark", vec![0, 1, 2])], gpos)),
        kern: Vec::new(),
    }
}

/// 種にする爆弾の、名前・大きさ・くり返す 10 字。ファイルを 8 KiB より小さく保ったまま、40 字で頭打ちに当たる大きさ（計画の頭打ちは、この
/// 大きさでは作れない）。
pub const SMALL: [(&str, u16, &str); 14] = [
    ("doubling", 8, "aaaaaaaaaa"),
    ("nested-doubling", 1, "aaaaaaaaaa"),
    ("nested-growth", 1, "aaaaaaaaaa"),
    ("mutual", 1, "ebebebebeb"),
    ("shared-features", 64, "ababababab"),
    ("repeated-feature", 64, "ababababab"),
    ("cursive-swing", 450, "ababababab"),
    ("mark-chain", 600, "accccccccc"),
    ("long-rules", 100, "eeeeeeeeee"),
    ("many-subtables", 1000, "eeeeeeeeee"),
    ("far-pairs", 100, "accccccccb"),
    ("one-cluster", 1, "aaaaaaaaaa"),
    ("wide-kern", 12, "ababababab"),
    ("long-joins", 1, "eeeeeeeeee"),
];

/// 爆弾の 10 字を、4 回くり返して組むバイト（`shape_ot` の読み方。どの feature も当て、座標は既定）。
fn tail(text: &str) -> [u8; TAIL] {
    let mut out = [0u8; TAIL];
    for (to, c) in out.iter_mut().zip(text.chars().cycle().take(10)) {
        *to = ('a'..='f').position(|x| x == c).expect("爆弾の字は a〜f") as u8;
    }
    // 長さ・くり返し・feature・`ss01` の値
    out[10..14].copy_from_slice(&[9, 3, 0b0010_0101, 1]);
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
    let text = |s: &str| s.repeat(usize::from(size).min(64) * 8 / s.chars().count());
    let mut out = Vec::new();
    let mut put = |name, spec: Spec, text: String| out.push((name, spec.tables(lettered(&CHARS, GLYPHS)), text));

    let single = |from, to| Lookup::new(1, vec![Sub::Single(vec![(from, to)])]);
    let double = Lookup::new(2, vec![Sub::Lists(vec![(1, vec![1, 1])])]);
    let n = size.min(600);
    put("doubling", gsub(every(n), vec![double.clone(); usize::from(n)]), text("a"));

    // 増やす lookup を文脈の中から何度も呼ぶ
    let records = |to: &[u16]| to.iter().map(|&l| (0, l)).collect::<Vec<_>>();
    let call = |to: &[u16]| Lookup::new(5, vec![Sub::Covers([vec![], covers(&[1]), vec![]], records(to))]);
    put("nested-doubling", gsub(vec![0], vec![call(&[1; 70]), double]), text("a"));

    // 63 段の入れ子の底で 1 字形を 64 に増やす：場所のずらしが、段の数だけ重なる
    let deep: Vec<Lookup> =
        (1..64).map(|k| call(&[k])).chain([Lookup::new(2, vec![Sub::Lists(vec![(1, vec![1; 64])])])]).collect();
    put("nested-growth", gsub(vec![0], deep), text("a"));

    // 頭打ちに当たっても結果に効いたとわかるように、先に e を a にする
    let first = single(5, 1);
    put("mutual", gsub(vec![0, 1, 2], vec![first.clone(), call(&[2, 2, 2]), call(&[1, 1, 1])]), text("eb"));

    // どの feature も同じ大きな並びを指し、可変の条件の行が何度も差し替える
    let tags: Vec<[u8; 4]> = [b"ccmp", b"kern", b"liga", b"rvrn", b"ss01", b"ss02"].map(|t| *t).to_vec();
    let many: Vec<([u8; 4], Vec<u16>)> =
        tags.iter().map(|&t| (t, (0..size.saturating_mul(4)).map(|k| k % 2).collect())).collect();
    let mut table = LayoutSpec::simple(&many, vec![single(1, 2); 2]);
    let row = |k: u16| VariationRow {
        conditions: vec![(0, -16384, 16384), (1, i16::try_from(k).unwrap_or(0) + 1, 0)],
        swaps: vec![(0, vec![1])],
    };
    table.variations = (0..size).map(row).collect();
    let axes = [*b"AAAA", *b"BBBB"].map(|t| (t, [-1 << 16, 0, 1 << 16]));
    let spec = Spec { gsub: Some(table.clone()), gpos: Some(table), ..Spec::default() };
    out.push(("shared-features", spec.tables(lettered(&CHARS, GLYPHS)).table(b"fvar", fvar(&axes, &[])), text("ab")));
    let mut put = |name, spec: Spec, text: String| out.push((name, spec.tables(lettered(&CHARS, GLYPHS)), text));

    // 言語の系が、同じ feature を何度も指す
    let long = LangSys { required: None, features: (0..size.saturating_mul(17)).map(|_| 0).collect() };
    let script = Script { tag: *b"DFLT", default: Some(long), langs: Vec::new() };
    let features = vec![(*b"liga", vec![0])];
    let lookups = vec![single(1, 2)];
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
    put(
        "long-rules",
        gsub(vec![0, 1], vec![first.clone(), Lookup::new(6, vec![Sub::Glyphs(vec![(1, rules)])])]),
        text("e"),
    );
    let nothing = Lookup { extended: true, ..Lookup::new(1, vec![Sub::Single(vec![(15, 1)]); usize::from(size)]) };
    let k = size.div_ceil(25);
    let many = [vec![first.clone()], vec![nothing; usize::from(k)]].concat();
    put("many-subtables", gsub(every(k + 1), many), "e".repeat(40));

    // 間の字形をすべて飛ばして探す組
    let pair = Sub::Pairs([4, 0], vec![(1, vec![(2, Value::advance(1), Value::default())])]);
    let far = Lookup { flag: 8, ..Lookup::new(2, vec![pair]) };
    put("far-pairs", gpos(every(n), vec![far; usize::from(n)]), format!("a{}b", text("c")));

    // 1 字を 16 の字形に増やし、同じまとまりの長い並びで合字を重ねる
    let ligature = |to: u16| Lookup::new(4, vec![Sub::Ligatures(vec![(1, vec![(to, vec![1])])])]);
    let grow = Lookup::new(2, vec![Sub::Lists(vec![(1, vec![1; 16])])]);
    put("one-cluster", gsub(vec![0, 1, 2, 3], vec![grow, ligature(1), ligature(1), ligature(2)]), text("a"));

    // 並びの向きと交わる向きの、どの組にも値のある `kern` の副表
    let pairs = |v: i16| KernPairs::Sorted((1..=8).flat_map(|a| (1..=8).map(move |b| (a, b, v))).collect());
    let kern = (0..n).map(|k| (if k % 2 == 0 { 1 } else { 5 }, pairs(k as i16 + 1))).collect();
    put("wide-kern", Spec { kern, ..Spec::default() }, text("ab"));

    // 63 字形の長い合字が、終わりの 1 字形の前まで合う
    let joined = |n: usize| (2, [vec![1; n], vec![9]].concat());
    let long = Lookup::new(4, vec![Sub::Ligatures(vec![(1, (0..62).rev().map(joined).collect())])]);
    put("long-joins", gsub(vec![0, 1, 2], vec![first.clone(), long.clone(), long]), text("e"));

    // 2 つ目の字形がどれとも合わない候補だけの、合字と文脈の規則（表の全体が、2 バイトの位置で指せるだけ）：比べて捨てるだけの軽い仕事
    let count = usize::from(size) * 8;
    let far = |sub| Lookup { extended: true, ..Lookup::new(4, vec![sub]) };
    let candidates = far(Sub::Ligatures(vec![(1, vec![(2, vec![9]); count])]));
    let rule = |chained: bool| Rule {
        back: if chained { vec![1; 4] } else { vec![] },
        input: vec![9],
        ahead: vec![],
        records: vec![(0, 0)],
    };
    let rules = |kind, chained| Lookup { kind, ..far(Sub::Glyphs(vec![(1, vec![rule(chained); count])])) };
    let cold = vec![first, candidates.clone(), rules(5, false), rules(6, true), candidates];
    put("cold-candidates", gsub(every(5), cold), text("e"));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_unique_and_files_are_small() {
        let seeds = seeds(&|_, _| true);
        let mut names: Vec<&String> = seeds.iter().map(|s| &s.0).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), seeds.len());
        assert!(seeds.iter().all(|s| s.1.len() < 8192 && s.1.len() > TAIL));
    }
}
