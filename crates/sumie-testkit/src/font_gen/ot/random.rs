//! 乱数の組版の表（種つき）。少ない字形と短い並びで、規則がよく当たるように作る。本家の HarfBuzz（`hb-shape`）との照らし
//! （`sumie-tools ot-diff`）と、変異の試験・ファズの種が使う。

use super::{
    Anchor, Bases, Classes, Cover, GdefSpec, KernPairs, KernSub, LangSys, LayoutSpec, Lookup, Marks, Rule, Script,
    Spec, Sub, Value, VariationRow, kern_indexed, kern_offsets, lettered,
};
use crate::chacha::ChaCha;
use crate::font_gen::{FontBuilder, VarData, fvar, var_store};

/// 字の並びに使う字（字形 1 から後ろの順）。7・8 番目は結合の記号（GDEF に分類がなければ、字から記号と決まる）、次の 6 つは
/// 見えない字（ZWNJ・ZWJ・単語をつなぐ字・タグの字・結合の記号でもある U+17B4 と CGJ）、終わりの 4 つはハングルの埋め字（見える）・囲む
/// 記号・送りのある記号・異体字セレクタ（見えない）。
pub const CHARS: [char; 18] = [
    'a',
    'b',
    'c',
    'd',
    'e',
    'f',
    '\u{301}',
    '\u{323}',
    '\u{200c}',
    '\u{200d}',
    '\u{2060}',
    '\u{e0041}',
    '\u{17b4}',
    '\u{34f}',
    '\u{3164}',
    '\u{20dd}',
    '\u{903}',
    '\u{fe0f}',
];
/// 字形の数（`cmap` にない字形は、置き換えた先だけに出る）。
pub const GLYPHS: u16 = 20;
/// 可変の軸の数。
pub const AXES: u16 = 2;

/// 何を作るか。
#[derive(Debug, Clone, Copy)]
pub struct Want<'a> {
    /// GSUB・GPOS の lookup の型（空なら表を作らない）
    pub gsub: &'a [u16],
    pub gpos: &'a [u16],
    pub kern: bool,
    /// 可変の条件と、可変の差分
    pub varied: bool,
    /// ときどき、同じ鍵が 2 つある並び・順の崩れた並びと、`kern` の形 2 の端の値・形 3 も作る
    pub odd: bool,
}

/// 何でも作る。
pub const ALL: Want<'static> =
    Want { gsub: &[1, 2, 3, 4, 5, 6, 8], gpos: &[1, 2, 3, 4, 5, 6, 7, 8], kern: true, varied: true, odd: true };

/// 合字の組：作る字形と、2 つ目からの部分。
type Join = (u16, Vec<u16>);

struct Gen<'r> {
    r: &'r mut ChaCha,
    varied: bool,
    /// GDEF の記号の組の数
    sets: u16,
    /// 作っている lookup の番号。文脈は、後ろの lookup だけを呼ぶ（輪になった呼びは、頭打ちの決めが相手と違う）
    index: u16,
    /// 前に作った 1 → 多の書いた並びと、合字の字形。あとの合字が、これをまとめる
    split: Vec<Vec<u16>>,
    joined: Vec<u16>,
}

/// 乱数の書体の表。
pub fn spec(r: &mut ChaCha, want: &Want<'_>) -> Spec {
    let varied = want.varied && r.chance(1, 2);
    let mut g = Gen { r, varied, sets: 0, index: 0, split: Vec::new(), joined: Vec::new() };
    let gdef = (varied || g.r.chance(4, 5)).then(|| g.gdef());
    let gsub = (!want.gsub.is_empty()).then(|| g.layout(want.gsub, false));
    // GPOS のない書体は、記号の送りの決めが違う
    let gpos = (!want.gpos.is_empty() && g.r.chance(5, 6)).then(|| g.layout(want.gpos, true));
    let kern = if want.kern && g.r.chance(1, 3) { g.kern() } else { Vec::new() };
    let mut out = Spec { gdef, gsub, gpos, kern };
    if want.odd {
        g.odd_kern(&mut out.kern);
        if g.r.chance(1, 3) {
            g.disorder(&mut out);
        }
    }
    out
}

/// 乱数の表を持つ書体。軸は 2 つ（既定は 0、-1〜1）。
pub fn font(spec: &Spec) -> FontBuilder {
    const ONE: i32 = 1 << 16;
    let axes = [(*b"AAAA", [-ONE, 0, ONE]), (*b"BBBB", [-ONE, 0, ONE])];
    spec.tables(lettered(&CHARS, GLYPHS)).table(b"fvar", fvar(&axes, &[]))
}

/// 乱数の字の並び。
pub fn text(r: &mut ChaCha) -> String {
    let n = r.range(1, 14);
    // 見えない字は少なめに
    let visible = !r.chance(1, 3);
    let mut out: Vec<char> =
        (0..n).map(|_| CHARS[r.below(if visible { 8 } else { CHARS.len() as u64 }) as usize]).collect();
    // 正準の順（下の記号が先）に並べておく。CGJ などを挟んだ組は並べ替わらない
    for run in out.split_mut(|c| !matches!(c, '\u{301}' | '\u{323}')) {
        run.sort_by_key(|&c| c == '\u{301}');
    }
    out.into_iter().collect()
}

/// 乱数の座標（F2DOT14）。±8192 では、差分がちょうど半分になりうる（丸めの向きが出る。本家の HarfBuzz は大きい方へ、harfrust は 0 から
/// 遠い方へ）。
pub fn coords(r: &mut ChaCha) -> [i16; 2] {
    core::array::from_fn(|_| *r.pick(&[0, 0, 1 << 14, -(1 << 14), 5000, -3333, 1 << 13, -(1 << 13)]).expect("空でない"))
}

/// 乱数の GSUB・GPOS の feature の名前（名前の順）。`ss01`・`ss02` は頼んだときだけ、ほかはいつも当てる。
pub const TAGS: [&[[u8; 4]]; 2] = [
    &[*b"ccmp", *b"liga", *b"rvrn", *b"ss01", *b"ss02"],
    &[*b"curs", *b"dist", *b"kern", *b"mark", *b"mkmk", *b"ss01", *b"ss02"],
];

impl Gen<'_> {
    fn below(&mut self, n: u16) -> u16 {
        self.r.below(u64::from(n)) as u16
    }

    fn glyph(&mut self) -> u16 {
        // 字のある字形をよく選ぶ（数の外の字形は、送りの決めが harfrust と本家の HarfBuzz で違う）
        let n = if self.r.chance(3, 4) { 8 } else { GLYPHS - 1 };
        1 + self.below(n)
    }

    fn glyphs(&mut self, num: u64, den: u64) -> Vec<u16> {
        let mut out: Vec<u16> = (1..GLYPHS).filter(|_| self.r.chance(num, den)).collect();
        if out.is_empty() {
            out.push(1 + self.below(8));
        }
        out
    }

    fn cover(&mut self, num: u64, den: u64) -> Cover {
        Cover { glyphs: self.glyphs(num, den), ranges: self.r.chance(1, 2) }
    }

    fn classes(&mut self, n: u16) -> Classes {
        let list = self.glyphs(2, 3).into_iter().map(|g| (g, self.below(n))).collect();
        Classes { list, ranges: self.r.chance(1, 2) }
    }

    fn list(&mut self, n: u64, mut one: impl FnMut(&mut Self) -> u16) -> Vec<u16> {
        let n = self.r.below(n + 1);
        (0..n).map(|_| one(self)).collect()
    }

    fn gdef(&mut self) -> GdefSpec {
        let kind = |g: &mut Self| match g.r.below(9) {
            0 => 0,
            1..=3 => 1,
            4 | 5 => 2,
            6..=7 => 3,
            _ => 4,
        };
        let classes = self
            .r
            .chance(5, 6)
            .then(|| Classes { list: (1..GLYPHS).map(|x| (x, kind(self))).collect(), ranges: self.r.chance(1, 2) });
        let mark_classes = self.r.chance(1, 2).then(|| self.classes(3));
        let mark_sets: Option<Vec<Cover>> = self.r.chance(1, 2).then(|| (0..2).map(|_| self.cover(1, 2)).collect());
        self.sets = mark_sets.as_ref().map_or(0, |s| s.len() as u16);
        let store = self.varied.then(|| self.store());
        GdefSpec { classes, mark_classes, mark_sets, store }
    }

    fn store(&mut self) -> Vec<u8> {
        const D: i16 = 1 << 14;
        let regions = [vec![[0, D, D], [0, 0, 0]], vec![[-D, -D, 0], [0, D / 2, D]], vec![[0, 0, 0], [0, D, D]]];
        let mut rows = |n: usize, most: i64| -> Vec<Vec<i32>> {
            let mut one = || (self.r.below(most as u64 * 2) as i64 - most) as i32;
            (0..3).map(|_| (0..n).map(|_| one()).collect()).collect()
        };
        let data = [
            VarData { regions: vec![0, 1, 2], words: 1, long: false, rows: rows(3, 100) },
            VarData { regions: vec![2, 0], words: 2, long: false, rows: rows(2, 500) },
        ];
        var_store(AXES, &regions, &data)
    }

    fn variation(&mut self) -> Option<(u16, u16)> {
        (self.varied && self.r.chance(1, 3)).then(|| (self.below(3), self.below(4)))
    }

    fn number(&mut self) -> i16 {
        self.r.below(400) as i16 - 200
    }

    fn value(&mut self) -> Value {
        Value { nums: core::array::from_fn(|_| self.number()), vars: core::array::from_fn(|_| self.variation()) }
    }

    fn format(&mut self) -> u16 {
        match self.r.below(4) {
            0 => 0,
            1 => 4,
            2 => self.below(16),
            _ => self.below(256),
        }
    }

    fn anchor(&mut self) -> Anchor {
        let format = if self.varied { 1 + self.below(3) } else { 1 + self.below(2) };
        let vars = if format == 3 { core::array::from_fn(|_| self.variation()) } else { [None; 2] };
        Anchor { format, at: [self.number(), self.number()], vars }
    }

    fn some_anchor(&mut self) -> Option<Anchor> {
        self.r.chance(4, 5).then(|| self.anchor())
    }

    fn layout(&mut self, kinds: &[u16], gpos: bool) -> LayoutSpec {
        let count = self.r.range(1, 6) as u16;
        let lookups: Vec<Lookup> = (0..count)
            .map(|k| {
                self.index = k;
                self.lookup(kinds, gpos, count)
            })
            .collect();
        let mut features: Vec<([u8; 4], Vec<u16>)> = Vec::new();
        for &t in TAGS[usize::from(gpos)] {
            if self.r.chance(2, 3) {
                let mut own = self.list(3, |g| g.below(count));
                own.sort_unstable();
                own.dedup();
                features.push((t, own));
            }
        }
        let n = features.len() as u16;
        let sys = |g: &mut Self| LangSys {
            required: (n > 0 && g.r.chance(1, 6)).then(|| g.below(n)),
            features: (0..n).filter(|_| g.r.chance(5, 6)).collect(),
        };
        let mut scripts = Vec::new();
        for tag in [*b"DFLT", *b"latn"] {
            if scripts.is_empty() || self.r.chance(1, 2) {
                let langs = if self.r.chance(1, 2) { vec![(*b"DEU ", sys(self))] } else { Vec::new() };
                scripts.push(Script { tag, default: self.r.chance(9, 10).then(|| sys(self)), langs });
            }
        }
        let mut variations = Vec::new();
        if self.varied && n > 0 && self.r.chance(1, 2) {
            for _ in 0..self.r.range(1, 3) {
                let conditions = (0..self.r.below(3)).map(|_| (self.below(2), self.edge(-1), self.edge(1))).collect();
                let mut swaps: Vec<(u16, Vec<u16>)> = Vec::new();
                for f in 0..n {
                    if self.r.chance(1, 2) {
                        swaps.push((f, self.list(3, |g| g.below(count))));
                    }
                }
                variations.push(VariationRow { conditions, swaps });
            }
        }
        LayoutSpec { scripts, features, lookups, variations }
    }

    /// 条件の端：`sign` の側の端か、真ん中の近く。
    fn edge(&mut self, sign: i16) -> i16 {
        if self.r.chance(1, 2) { sign * (1 << 14) } else { self.r.below(12000) as i16 - 6000 }
    }

    fn lookup(&mut self, kinds: &[u16], gpos: bool, count: u16) -> Lookup {
        // 文脈は後ろの lookup を呼ぶので、終わりの lookup は、できればほかの型にする
        let plain: Vec<u16> =
            kinds.iter().copied().filter(|k| !matches!((gpos, k), (false, 5 | 6) | (true, 7 | 8))).collect();
        let last = self.index + 1 == count && !plain.is_empty();
        let kind = *self.r.pick(if last { &plain } else { kinds }).expect("型");
        let mut flag = 0;
        if self.r.chance(1, 2) {
            for bit in [2, 4, 8] {
                if self.r.chance(1, 3) {
                    flag |= bit;
                }
            }
            if self.r.chance(1, 4) {
                flag |= (1 + self.below(2)) << 8;
            }
        }
        if gpos && kind == 3 && self.r.chance(1, 2) {
            flag |= 1;
        }
        // ときどき、GDEF にない組も指す
        let filter = self.r.chance(1, 8).then(|| self.below(self.sets + 1));
        let subs = (0..self.r.range(1, 3)).map(|_| self.sub(kind, gpos, count)).collect();
        Lookup { kind, flag, filter, extended: self.r.chance(1, 6), subs }
    }

    fn sub(&mut self, kind: u16, gpos: bool, count: u16) -> Sub {
        match (gpos, kind) {
            (false, 1) if self.r.chance(1, 2) => {
                let (mut cover, by) = (self.cover(1, 3), self.below(5) as i16 - 2);
                cover.glyphs.retain(|&g| (1..GLYPHS as i16).contains(&(g as i16 + by)));
                Sub::Shift(cover, by)
            }
            (false, 1) => Sub::Single(self.glyphs(1, 3).into_iter().map(|g| (g, self.glyph())).collect()),
            (false, 2 | 3) => {
                let lists: Vec<(u16, Vec<u16>)> =
                    self.glyphs(1, 3).into_iter().map(|g| (g, self.list(3, Self::glyph))).collect();
                if kind == 2 {
                    self.split.extend(lists.iter().filter(|l| l.1.len() > 1).map(|l| l.1.clone()));
                }
                Sub::Lists(lists)
            }
            (false, 4) => {
                let mut sets: Vec<(u16, Vec<Join>)> = Vec::new();
                // 前に増やした並びか、前に作った合字を、さらにまとめる
                for _ in 0..self.r.below(3) {
                    let mut parts = match (self.r.below(3), self.r.pick(&self.split), self.r.pick(&self.joined)) {
                        (0, Some(s), _) => s.clone(),
                        (1, Some(s), _) => [&[1 + self.r.below(8) as u16], s.as_slice()].concat(),
                        (_, _, Some(&j)) => vec![j, self.glyph()],
                        _ => continue,
                    };
                    if self.r.chance(1, 3) {
                        parts.push(self.glyph());
                    }
                    let (first, own) = (parts.remove(0), self.glyph());
                    if sets.iter().all(|s| s.0 != first) {
                        sets.push((first, vec![(own, parts)]));
                    }
                }
                let one = |s: &mut Self| (s.glyph(), s.list(3, Self::glyph));
                for g in self.glyphs(1, 2) {
                    if sets.iter().all(|s| s.0 != g) {
                        sets.push((g, (0..self.r.range(1, 4)).map(|_| one(self)).collect()));
                    }
                }
                sets.sort_by_key(|s| s.0);
                self.joined.extend(sets.iter().flat_map(|s| &s.1).filter(|l| !l.1.is_empty()).map(|l| l.0));
                Sub::Ligatures(sets)
            }
            (false, 8) => {
                let around = |s: &mut Self| (0..s.r.below(3)).map(|_| s.cover(2, 3)).collect();
                let map = self.glyphs(1, 2).into_iter().map(|g| (g, self.glyph())).collect();
                Sub::Reverse(around(self), map, around(self))
            }
            (true, 1) if self.r.chance(1, 2) => Sub::Value(self.cover(1, 2), self.format(), self.value()),
            (true, 1) => Sub::Values(self.format(), self.glyphs(1, 2).into_iter().map(|g| (g, self.value())).collect()),
            (true, 2) if self.r.chance(1, 2) => {
                let formats = [self.format(), self.format()];
                let set =
                    |s: &mut Self| s.glyphs(1, 2).into_iter().map(|g| (g, s.value(), s.value())).collect::<Vec<_>>();
                Sub::Pairs(formats, self.glyphs(1, 2).into_iter().map(|g| (g, set(self))).collect())
            }
            (true, 2) => {
                let formats = [self.format(), self.format()];
                // 書いた分類はどれも数の中（数の外の分類は、harfrust が表の外の値を読むので、手作りの試験で見る）
                let sizes = [self.r.range(3, 4), self.r.range(3, 4)];
                let rows = (0..sizes[0]).map(|_| (0..sizes[1]).map(|_| (self.value(), self.value())).collect());
                let rows = rows.collect();
                Sub::PairClasses(formats, self.cover(1, 2), [self.classes(3), self.classes(3)], rows)
            }
            (true, 3) => Sub::Cursive(
                self.glyphs(2, 3).into_iter().map(|g| (g, self.some_anchor(), self.some_anchor())).collect(),
            ),
            (true, 4 | 6) => {
                let (classes, marks) = self.marks();
                let bases: Bases = self.glyphs(2, 3).into_iter().map(|g| (g, self.row(classes))).collect();
                Sub::Marks(classes, marks, bases)
            }
            (true, 5) => {
                let (classes, marks) = self.marks();
                let parts = |s: &mut Self| (0..s.r.below(4)).map(|_| s.row(classes)).collect::<Vec<_>>();
                let list = self.glyphs(2, 3).into_iter().map(|g| (g, parts(self))).collect();
                Sub::MarkLigatures(classes, marks, list)
            }
            _ => self.context(count),
        }
    }

    fn marks(&mut self) -> (u16, Marks) {
        let classes = 1 + self.below(3);
        // 分類の数を超える記号もまれに作る
        let marks = self.glyphs(1, 2).into_iter().map(|g| (g, self.below(classes + 1), self.anchor())).collect();
        (classes, marks)
    }

    fn row(&mut self, classes: u16) -> Vec<Option<Anchor>> {
        (0..classes).map(|_| self.some_anchor()).collect()
    }

    /// 規則 1 つ。どの並びも半分は空にする（長い規則は、短い字の並びではほとんど合わない）。
    fn rule(&mut self, count: u16, mut one: impl FnMut(&mut Self) -> u16) -> Rule {
        let mut short = |s: &mut Self, n: u64| if s.r.chance(1, 2) { Vec::new() } else { s.list(n, &mut one) };
        let (back, input, ahead) = (short(self, 2), short(self, 3), short(self, 2));
        let records = self.records(count, input.len() as u16 + 1);
        Rule { back, input, ahead, records }
    }

    /// `len` 個の並びの場所（まれに外も）に、後ろの lookup を当てる記録。
    fn records(&mut self, count: u16, len: u16) -> Vec<(u16, u16)> {
        let from = self.index + 1;
        if from >= count {
            return Vec::new();
        }
        let spot = |s: &mut Self| if s.r.chance(1, 6) { s.below(4) } else { s.below(len) };
        (0..self.r.range(1, 4)).map(|_| (spot(self), from + self.below(count - from))).collect()
    }

    fn context(&mut self, count: u16) -> Sub {
        match self.r.below(3) {
            0 => {
                let set = |s: &mut Self| (0..s.r.range(1, 3)).map(|_| s.rule(count, Self::glyph)).collect();
                Sub::Glyphs(self.glyphs(2, 3).into_iter().map(|g| (g, set(self))).collect())
            }
            1 => {
                let classes = core::array::from_fn(|_| self.classes(3));
                let sets = (0..self.r.range(1, 4))
                    .map(|_| {
                        self.r
                            .chance(5, 6)
                            .then(|| (0..self.r.range(1, 3)).map(|_| self.rule(count, |s| s.below(3))).collect())
                    })
                    .collect();
                Sub::Classes(self.cover(2, 3), classes, sets)
            }
            _ => {
                let mut covers =
                    |lo: u64, hi: u64| -> Vec<Cover> { (0..self.r.range(lo, hi)).map(|_| self.cover(2, 3)).collect() };
                let lists = [covers(0, 2), covers(1, 3), covers(0, 2)];
                let len = lists[1].len() as u16;
                Sub::Covers(lists, self.records(count, len))
            }
        }
    }

    /// `kern` の副表のいくつかを、形 2 の端の値（奇数の位置・値 1・並びの外）か、形 3 に替える。
    fn odd_kern(&mut self, subs: &mut [KernSub]) {
        for k in subs {
            if self.r.chance(1, 2) {
                continue;
            }
            let count = self.r.range(1, 8) as usize;
            let values: Vec<i16> = (0..count).map(|_| self.number()).collect();
            k.1 = if self.r.chance(1, 2) {
                let near = [0, 1, 2, 3, 4, 5, 14, 14, 15, 16, 18, 20, 14 + 2 * count as u16, 60, 65_535];
                let side = |s: &mut Self| -> Vec<u16> {
                    (0..s.r.range(1, 7)).map(|_| *s.r.pick(&near).expect("空でない")).collect()
                };
                let (left, right) = (side(self), side(self));
                kern_offsets((1 + self.below(4), &left), (1 + self.below(4), &right), &values)
            } else {
                let glyphs = *self.r.pick(&[0u16, 1, 3, 6, GLYPHS, GLYPHS]).expect("空でない");
                let mut small = |n: u16, most: u16| -> Vec<u8> { (0..n).map(|_| self.below(most) as u8).collect() };
                let (left, right) = (small(glyphs, 4), small(glyphs, 4));
                let (rows, columns) = (1 + small(1, 3)[0], 1 + small(1, 3)[0]);
                let index = small(u16::from(rows * columns), count as u16 + 1);
                kern_indexed(&left, &right, &values, columns, &index)
            };
            // 後ろの余り
            if let (true, KernPairs::Raw(_, body)) = (self.r.chance(1, 4), &mut k.1) {
                body.extend([0, 1, 0, 1]);
            }
        }
    }

    /// 並びのいくつかで、同じ鍵をもう 1 つ書くか、隣と入れ替える。
    fn disorder(&mut self, spec: &mut Spec) {
        if let Some(d) = &mut spec.gdef {
            for c in d.classes.iter_mut().chain(&mut d.mark_classes) {
                self.shuffle(&mut c.list, |x, y| x.0 = y.0);
            }
            // 記号の組は作らない：本家は、順の崩れた組でも、入っているかだけで見る（重なりは結果に出ない）
        }
        for l in spec.gsub.iter_mut().chain(&mut spec.gpos) {
            self.shuffle(&mut l.scripts, |x, y| x.tag = y.tag);
            for s in &mut l.scripts {
                self.shuffle(&mut s.langs, |x, y| x.0 = y.0);
            }
            // 可変の差し替えは、重なりだけ作る：順の崩れた並びは、本家が頭から順に見るので、2 分で探す sumie と違う（わざと壊した表）
            for v in l.variations.iter_mut().filter(|v| !v.swaps.is_empty()) {
                if self.r.chance(1, 2) {
                    let i = self.r.below(v.swaps.len() as u64) as usize;
                    let lookups = self.r.pick(&v.swaps).expect("空でない").1.clone();
                    v.swaps.insert(i, (v.swaps[i].0, lookups));
                }
            }
            for s in l.lookups.iter_mut().flat_map(|l| &mut l.subs) {
                self.disorder_sub(s);
            }
        }
        for k in &mut spec.kern {
            if let KernPairs::Sorted(p) = &mut k.1 {
                self.shuffle(p, |x, y| (x.0, x.1) = (y.0, y.1));
            }
        }
    }

    fn disorder_sub(&mut self, sub: &mut Sub) {
        let covers: Vec<&mut Cover> = match sub {
            Sub::Shift(c, _) | Sub::Value(c, ..) => vec![c],
            Sub::Single(l) => return self.shuffle(l, |x, y| x.0 = y.0),
            Sub::Lists(l) => return self.shuffle(l, |x, y| x.0 = y.0),
            Sub::Ligatures(l) => return self.shuffle(l, |x, y| x.0 = y.0),
            Sub::Glyphs(l) => return self.shuffle(l, |x, y| x.0 = y.0),
            Sub::Values(_, l) => return self.shuffle(l, |x, y| x.0 = y.0),
            Sub::Cursive(l) => return self.shuffle(l, |x, y| x.0 = y.0),
            Sub::Pairs(_, l) => {
                for set in &mut *l {
                    self.shuffle(&mut set.1, |x, y| x.0 = y.0);
                }
                return self.shuffle(l, |x, y| x.0 = y.0);
            }
            Sub::PairClasses(_, c, classes, _) => {
                classes.iter_mut().for_each(|c| self.shuffle(&mut c.list, |x, y| x.0 = y.0));
                vec![c]
            }
            Sub::Classes(c, classes, _) => {
                classes.iter_mut().for_each(|c| self.shuffle(&mut c.list, |x, y| x.0 = y.0));
                vec![c]
            }
            Sub::Marks(_, marks, bases) => {
                self.shuffle(marks, |x, y| x.0 = y.0);
                return self.shuffle(bases, |x, y| x.0 = y.0);
            }
            Sub::MarkLigatures(_, marks, parts) => {
                self.shuffle(marks, |x, y| x.0 = y.0);
                return self.shuffle(parts, |x, y| x.0 = y.0);
            }
            Sub::Reverse(back, map, ahead) => {
                self.shuffle(map, |x, y| x.0 = y.0);
                back.iter_mut().chain(ahead).collect()
            }
            Sub::Covers(lists, _) => lists.iter_mut().flatten().collect(),
            Sub::Raw(_) => return,
        };
        for c in covers {
            self.shuffle(&mut c.glyphs, |x, y| *x = *y);
        }
    }

    /// `same(x, y)` は、`x` の鍵を `y` と同じにする。
    fn shuffle<T: Clone>(&mut self, list: &mut Vec<T>, same: impl Fn(&mut T, &T)) {
        while !list.is_empty() && self.r.chance(1, 3) {
            let i = self.r.below(list.len() as u64) as usize;
            if self.r.chance(3, 4) {
                let mut one = self.r.pick(list).expect("空でない").clone();
                same(&mut one, &list[i]);
                list.insert(i, one);
            } else if i > 0 {
                list.swap(i - 1, i);
            }
        }
    }

    fn kern(&mut self) -> Vec<KernSub> {
        let one = |s: &mut Self| {
            let flags = *s.r.pick(&[1u8, 1, 1, 5, 3, 9, 0, 4, 12]).expect("空でない");
            let pairs = if s.r.chance(1, 2) {
                let mut p: Vec<(u16, u16, i16)> = Vec::new();
                for a in s.glyphs(1, 2) {
                    p.extend(s.glyphs(1, 2).into_iter().map(|b| (a, b, s.number())));
                }
                KernPairs::Sorted(p)
            } else {
                let rows = (0..3).map(|_| (0..3).map(|_| s.number()).collect()).collect();
                KernPairs::Classes(s.classes(3), s.classes(3), rows)
            };
            (flags, pairs)
        };
        (0..self.r.range(1, 3)).map(|_| one(self)).collect()
    }
}
