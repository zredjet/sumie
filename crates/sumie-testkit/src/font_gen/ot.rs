//! OpenType の組版の表（GDEF・GSUB・GPOS・OpenType の形の `kern`）の組み立て（M5 の単位 O）。表の中身を値の木（[`Spec`]）で書き、
//! [`Spec::tables`] が仕様の形に直す。壊した表は、直したバイト列を試験の側で変える。

use super::{Be, FontBuilder, cmap, cmap12};

/// 自分の後ろに並べる子を、位置（Offset16・Offset32）で指す塊。位置は塊の頭から。
#[derive(Debug, Clone, Default)]
pub struct Node {
    data: Be,
    children: Vec<(usize, bool, Vec<u8>)>,
}

impl Node {
    pub fn new() -> Node {
        Node::default()
    }

    pub fn u16(mut self, v: u16) -> Node {
        self.data = self.data.u16(v);
        self
    }

    pub fn count(self, n: usize) -> Node {
        self.u16(u16::try_from(n).expect("数は 65,535 まで"))
    }

    pub fn i16(mut self, v: i16) -> Node {
        self.data = self.data.i16(v);
        self
    }

    pub fn u32(mut self, v: u32) -> Node {
        self.data = self.data.u32(v);
        self
    }

    pub fn tag(mut self, t: &[u8; 4]) -> Node {
        self.data = self.data.bytes(t);
        self
    }

    /// 子を指す 2 バイトの位置（`None` なら 0）。
    pub fn link(self, child: Option<Vec<u8>>) -> Node {
        let at = self.data.len();
        let mut n = self.u16(0);
        n.children.extend(child.map(|c| (at, false, c)));
        n
    }

    /// 子を指す 4 バイトの位置。
    pub fn link32(self, child: Option<Vec<u8>>) -> Node {
        let at = self.data.len();
        let mut n = self.u32(0);
        n.children.extend(child.map(|c| (at, true, c)));
        n
    }

    /// 並べて、位置を埋める。同じ中身の子は 1 つにまとめる。
    pub fn build(self) -> Vec<u8> {
        let mut out = self.data;
        let mut placed: Vec<(Vec<u8>, usize)> = Vec::new();
        for (at, long, child) in self.children {
            let to = match placed.iter().find(|p| p.0 == child) {
                Some(p) => p.1,
                None => {
                    let to = out.len();
                    out = out.bytes(&child);
                    placed.push((child, to));
                    to
                }
            };
            if long {
                out.put_u32(at, u32::try_from(to).expect("位置"));
            } else {
                out.put_u16(at, u16::try_from(to).expect("2 バイトの位置に収まらない"));
            }
        }
        out.0
    }
}

/// カバレッジ（字形の番号の順。`ranges` なら範囲の形）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cover {
    pub glyphs: Vec<u16>,
    pub ranges: bool,
}

/// 続く番号をまとめた範囲（始まり, 終わり, `same` が続く間）。
fn runs<T: Copy + PartialEq>(list: &[(u16, T)]) -> Vec<(u16, u16, T)> {
    let mut out: Vec<(u16, u16, T)> = Vec::new();
    for &(g, v) in list {
        match out.last_mut().filter(|r| r.1.checked_add(1) == Some(g) && r.2 == v) {
            Some(r) => r.1 = g,
            None => out.push((g, g, v)),
        }
    }
    out
}

impl Cover {
    pub fn of(glyphs: &[u16]) -> Cover {
        Cover { glyphs: glyphs.to_vec(), ranges: false }
    }

    pub fn build(&self) -> Vec<u8> {
        if !self.ranges {
            let n = Node::new().u16(1).count(self.glyphs.len());
            return self.glyphs.iter().fold(n, |n, &g| n.u16(g)).build();
        }
        let list: Vec<(u16, ())> = self.glyphs.iter().map(|&g| (g, ())).collect();
        let runs = runs(&list);
        let mut n = Node::new().u16(2).count(runs.len());
        let mut index = 0u16;
        for (a, b, ()) in runs {
            n = n.u16(a).u16(b).u16(index);
            index += b - a + 1;
        }
        n.build()
    }
}

/// 分類の定義（字形の番号の順。`ranges` か、わざと順を崩した一覧なら、範囲の形）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Classes {
    pub list: Vec<(u16, u16)>,
    pub ranges: bool,
}

impl Classes {
    pub fn of(list: &[(u16, u16)]) -> Classes {
        Classes { list: list.to_vec(), ranges: false }
    }

    pub fn get(&self, g: u16) -> u16 {
        self.list.iter().find(|x| x.0 == g).map_or(0, |x| x.1)
    }

    pub fn build(&self) -> Vec<u8> {
        if self.ranges || self.list.is_empty() || !self.list.is_sorted_by_key(|x| x.0) {
            let runs = runs(&self.list);
            let n = Node::new().u16(2).count(runs.len());
            return runs.iter().fold(n, |n, r| n.u16(r.0).u16(r.1).u16(r.2)).build();
        }
        let (first, last) = (self.list[0].0, self.list[self.list.len() - 1].0);
        let n = Node::new().u16(1).u16(first).count(usize::from(last - first) + 1);
        (first..=last).fold(n, |n, g| n.u16(self.get(g))).build()
    }
}

/// 文脈の規則 1 つ：前の文脈（近い順）・当てる並び（今の字形を除く）・後ろの文脈・（場所, lookup）の記録。値は字形か分類。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Rule {
    pub back: Vec<u16>,
    pub input: Vec<u16>,
    pub ahead: Vec<u16>,
    pub records: Vec<(u16, u16)>,
}

/// 位置の値の記録（横の位置・縦の位置・横の送り・縦の送り）と、それぞれの可変の差分の番号。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Value {
    pub nums: [i16; 4],
    pub vars: [Option<(u16, u16)>; 4],
}

impl Value {
    pub fn advance(v: i16) -> Value {
        Value { nums: [0, 0, v, 0], vars: [None; 4] }
    }

    fn write(&self, mut n: Node, format: u16) -> Node {
        for bit in 0..8 {
            if format >> bit & 1 == 0 {
                continue;
            }
            n = if bit < 4 { n.i16(self.nums[bit]) } else { n.link(self.vars[bit - 4].map(variation)) };
        }
        n
    }
}

/// 可変の差分の番号（VariationIndex の表）。
fn variation((outer, inner): (u16, u16)) -> Vec<u8> {
    Node::new().u16(outer).u16(inner).u16(0x8000).build()
}

/// 点（形 1・2・3。形 3 だけが可変の差分を持つ）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Anchor {
    pub format: u16,
    pub at: [i16; 2],
    pub vars: [Option<(u16, u16)>; 2],
}

impl Anchor {
    pub fn new(x: i16, y: i16) -> Anchor {
        Anchor { format: 1, at: [x, y], vars: [None; 2] }
    }

    pub fn build(&self) -> Vec<u8> {
        let n = Node::new().u16(self.format).i16(self.at[0]).i16(self.at[1]);
        match self.format {
            2 => n.u16(0).build(),
            3 => self.vars.iter().fold(n, |n, v| n.link(v.map(variation))).build(),
            _ => n.build(),
        }
    }
}

/// 記号の並び（字形, 分類, 点）。
pub type Marks = Vec<(u16, u16, Anchor)>;
/// 記号の付く字形の並び（字形, 分類ごとの点）。
pub type Bases = Vec<(u16, Vec<Option<Anchor>>)>;

/// 合字の組：（合字の番号・2 つ目からの字形）の並び。
pub type LigatureSet = Vec<(u16, Vec<u16>)>;
/// 組の詰め：（2 つ目の字形・1 つ目の値・2 つ目の値）の並び。
pub type PairSet = Vec<(u16, Value, Value)>;

/// lookup の中身（subtable）。型は [`Lookup::kind`]。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sub {
    /// GSUB 1.1
    Shift(Cover, i16),
    /// GSUB 1.2
    Single(Vec<(u16, u16)>),
    /// GSUB 2（1 → 多）・3（選び替え）
    Lists(Vec<(u16, Vec<u16>)>),
    /// GSUB 4：1 つ目の字形ごとに（合字, 続く字形）
    Ligatures(Vec<(u16, LigatureSet)>),
    /// GSUB 8：前（近い順）・置き換え・後ろ
    Reverse(Vec<Cover>, Vec<(u16, u16)>, Vec<Cover>),
    /// 文脈の形 1：1 つ目の字形ごとの規則
    Glyphs(Vec<(u16, Vec<Rule>)>),
    /// 文脈の形 2：カバレッジ・分類（前・当てる並び・後ろ）・1 つ目の分類ごとの規則
    Classes(Cover, [Classes; 3], Vec<Option<Vec<Rule>>>),
    /// 文脈の形 3：前（近い順）・当てる並び・後ろ・記録
    Covers([Vec<Cover>; 3], Vec<(u16, u16)>),
    /// GPOS 1.1・1.2（値の形・値）
    Value(Cover, u16, Value),
    Values(u16, Vec<(u16, Value)>),
    /// GPOS 2.1（2 つの値の形・1 つ目の字形ごとに（2 つ目, 値, 値））
    Pairs([u16; 2], Vec<(u16, PairSet)>),
    /// GPOS 2.2（2 つの値の形・カバレッジ・2 つの分類・分類の組ごとの値）
    PairClasses([u16; 2], Cover, [Classes; 2], Vec<Vec<(Value, Value)>>),
    /// GPOS 3（字形・入口・出口）
    Cursive(Vec<(u16, Option<Anchor>, Option<Anchor>)>),
    /// GPOS 4・6（記号の分類の数・記号・付く字形）
    Marks(u16, Marks, Bases),
    /// GPOS 5（付く合字の、部分ごと・分類ごとの点）
    MarkLigatures(u16, Marks, Vec<(u16, Vec<Vec<Option<Anchor>>>)>),
    /// そのままのバイト列
    Raw(Vec<u8>),
}

fn cover_of<T>(list: &[(u16, T)]) -> Option<Vec<u8>> {
    Some(Cover { glyphs: list.iter().map(|x| x.0).collect(), ranges: list.len() > 3 }.build())
}

fn array(values: &[u16]) -> Vec<u8> {
    values.iter().fold(Node::new().count(values.len()), |n, &v| n.u16(v)).build()
}

fn records(n: Node, records: &[(u16, u16)]) -> Node {
    records.iter().fold(n, |n, r| n.u16(r.0).u16(r.1))
}

fn rules(list: &[Rule], chained: bool) -> Vec<u8> {
    let one = |r: &Rule| {
        let put = |n: Node, v: &[u16]| v.iter().fold(n, |n, &v| n.u16(v));
        if !chained {
            let n = Node::new().count(r.input.len() + 1).count(r.records.len());
            return records(put(n, &r.input), &r.records).build();
        }
        let n = put(Node::new().count(r.back.len()), &r.back).count(r.input.len() + 1);
        let n = put(put(n, &r.input).count(r.ahead.len()), &r.ahead);
        records(n.count(r.records.len()), &r.records).build()
    };
    list.iter().fold(Node::new().count(list.len()), |n, r| n.link(Some(one(r)))).build()
}

fn mark_array(marks: &Marks) -> Vec<u8> {
    let n = Node::new().count(marks.len());
    marks.iter().fold(n, |n, m| n.u16(m.1).link(Some(m.2.build()))).build()
}

/// 行と列の点（基本の字形の表・合字の部分の表）。
fn anchors<'a>(rows: impl ExactSizeIterator<Item = &'a Vec<Option<Anchor>>>) -> Vec<u8> {
    let n = Node::new().count(rows.len());
    rows.flatten().fold(n, |n, a| n.link(a.map(|a| a.build()))).build()
}

impl Sub {
    fn build(&self, kind: u16, gpos: bool) -> Vec<u8> {
        let chained = kind == if gpos { 8 } else { 6 };
        let covers = |n: Node, list: &[Cover]| list.iter().fold(n, |n, c| n.link(Some(c.build())));
        match self {
            Sub::Shift(c, d) => Node::new().u16(1).link(Some(c.build())).i16(*d).build(),
            Sub::Single(map) => {
                let n = Node::new().u16(2).link(cover_of(map)).count(map.len());
                map.iter().fold(n, |n, m| n.u16(m.1)).build()
            }
            Sub::Lists(map) => {
                let n = Node::new().u16(1).link(cover_of(map)).count(map.len());
                map.iter().fold(n, |n, m| n.link(Some(array(&m.1)))).build()
            }
            Sub::Ligatures(map) => {
                let one = |l: &(u16, Vec<u16>)| {
                    let n = Node::new().u16(l.0).count(l.1.len() + 1);
                    l.1.iter().fold(n, |n, &g| n.u16(g)).build()
                };
                let set = |s: &Vec<(u16, Vec<u16>)>| {
                    s.iter().fold(Node::new().count(s.len()), |n, l| n.link(Some(one(l)))).build()
                };
                let n = Node::new().u16(1).link(cover_of(map)).count(map.len());
                map.iter().fold(n, |n, m| n.link(Some(set(&m.1)))).build()
            }
            Sub::Reverse(back, map, ahead) => {
                let n = Node::new().u16(1).link(cover_of(map)).count(back.len());
                let n = covers(covers(n, back).count(ahead.len()), ahead).count(map.len());
                map.iter().fold(n, |n, m| n.u16(m.1)).build()
            }
            Sub::Glyphs(map) => {
                let n = Node::new().u16(1).link(cover_of(map)).count(map.len());
                map.iter().fold(n, |n, m| n.link(Some(rules(&m.1, chained)))).build()
            }
            Sub::Classes(c, classes, sets) => {
                let n = Node::new().u16(2).link(Some(c.build()));
                let n = if chained {
                    classes.iter().fold(n, |n, c| n.link(Some(c.build())))
                } else {
                    n.link(Some(classes[1].build()))
                };
                let set = |s: &Option<Vec<Rule>>| s.as_ref().map(|s| rules(s, chained));
                sets.iter().fold(n.count(sets.len()), |n, s| n.link(set(s))).build()
            }
            Sub::Covers([back, input, ahead], list) => {
                if !chained {
                    let n = Node::new().u16(3).count(input.len()).count(list.len());
                    return records(covers(n, input), list).build();
                }
                let n = covers(Node::new().u16(3).count(back.len()), back);
                let n = covers(covers(n.count(input.len()), input).count(ahead.len()), ahead);
                records(n.count(list.len()), list).build()
            }
            Sub::Value(c, format, v) => v.write(Node::new().u16(1).link(Some(c.build())).u16(*format), *format).build(),
            Sub::Values(format, list) => {
                let n = Node::new().u16(2).link(cover_of(list)).u16(*format).count(list.len());
                list.iter().fold(n, |n, v| v.1.write(n, *format)).build()
            }
            Sub::Pairs([a, b], list) => {
                let set = |s: &Vec<(u16, Value, Value)>| {
                    let n = Node::new().count(s.len());
                    s.iter().fold(n, |n, p| p.2.write(p.1.write(n.u16(p.0), *a), *b)).build()
                };
                let n = Node::new().u16(1).link(cover_of(list)).u16(*a).u16(*b).count(list.len());
                list.iter().fold(n, |n, p| n.link(Some(set(&p.1)))).build()
            }
            Sub::PairClasses([a, b], c, classes, rows) => {
                let n = Node::new().u16(2).link(Some(c.build())).u16(*a).u16(*b);
                let n = classes.iter().fold(n, |n, c| n.link(Some(c.build())));
                let n = n.count(rows.len()).count(rows.first().map_or(0, Vec::len));
                rows.iter().flatten().fold(n, |n, v| v.1.write(v.0.write(n, *a), *b)).build()
            }
            Sub::Cursive(list) => {
                let cover = Cover { glyphs: list.iter().map(|x| x.0).collect(), ranges: false }.build();
                let n = Node::new().u16(1).link(Some(cover)).count(list.len());
                list.iter().fold(n, |n, r| n.link(r.1.map(|a| a.build())).link(r.2.map(|a| a.build()))).build()
            }
            Sub::Marks(classes, marks, bases) => {
                let mark_cover = Cover { glyphs: marks.iter().map(|m| m.0).collect(), ranges: false }.build();
                Node::new()
                    .u16(1)
                    .link(Some(mark_cover))
                    .link(cover_of(bases))
                    .u16(*classes)
                    .link(Some(mark_array(marks)))
                    .link(Some(anchors(bases.iter().map(|b| &b.1))))
                    .build()
            }
            Sub::MarkLigatures(classes, marks, ligatures) => {
                let mark_cover = Cover { glyphs: marks.iter().map(|m| m.0).collect(), ranges: false }.build();
                let n = Node::new().count(ligatures.len());
                let array = ligatures.iter().fold(n, |n, l| n.link(Some(anchors(l.1.iter())))).build();
                Node::new()
                    .u16(1)
                    .link(Some(mark_cover))
                    .link(cover_of(ligatures))
                    .u16(*classes)
                    .link(Some(mark_array(marks)))
                    .link(Some(array))
                    .build()
            }
            Sub::Raw(d) => d.clone(),
        }
    }
}

/// lookup 1 つ。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Lookup {
    pub kind: u16,
    /// 下の 4 つの桁と、上の 8 桁（記号の分類）。組の桁（0x10）は `filter` から
    pub flag: u16,
    pub filter: Option<u16>,
    /// 中身を 4 バイトの位置の先に置く（GSUB 7・GPOS 9）
    pub extended: bool,
    pub subs: Vec<Sub>,
}

impl Lookup {
    pub fn new(kind: u16, subs: Vec<Sub>) -> Lookup {
        Lookup { kind, subs, ..Lookup::default() }
    }

    fn build(&self, gpos: bool) -> Vec<u8> {
        let extension = if gpos { 9 } else { 7 };
        let kind = if self.extended { extension } else { self.kind };
        let flag = self.flag | if self.filter.is_some() { 0x10 } else { 0 };
        let n = Node::new().u16(kind).u16(flag).count(self.subs.len());
        let n = self.subs.iter().fold(n, |n, s| {
            let d = s.build(self.kind, gpos);
            n.link(Some(if self.extended { Node::new().u16(1).u16(self.kind).link32(Some(d)).build() } else { d }))
        });
        match self.filter {
            Some(set) => n.u16(set).build(),
            None => n.build(),
        }
    }
}

/// 言語の系（いつも当てる feature と、feature の番号）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LangSys {
    pub required: Option<u16>,
    pub features: Vec<u16>,
}

impl LangSys {
    fn build(&self) -> Vec<u8> {
        let n = Node::new().u16(0).u16(self.required.unwrap_or(u16::MAX)).count(self.features.len());
        self.features.iter().fold(n, |n, &f| n.u16(f)).build()
    }
}

/// 文字の種類（名前・既定の系・言語ごとの系。名前の順）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Script {
    pub tag: [u8; 4],
    pub default: Option<LangSys>,
    pub langs: Vec<([u8; 4], LangSys)>,
}

/// 可変の条件の 1 行：条件（軸・下・上）と、差し替える feature（番号と lookup の並び）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VariationRow {
    pub conditions: Vec<(u16, i16, i16)>,
    pub swaps: Vec<(u16, Vec<u16>)>,
}

/// GSUB か GPOS。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LayoutSpec {
    pub scripts: Vec<Script>,
    /// 名前と lookup の番号
    pub features: Vec<([u8; 4], Vec<u16>)>,
    pub lookups: Vec<Lookup>,
    pub variations: Vec<VariationRow>,
}

impl LayoutSpec {
    /// どの文字の種類・言語でも、書いた feature を全部持つ表。
    pub fn simple(features: &[([u8; 4], Vec<u16>)], lookups: Vec<Lookup>) -> LayoutSpec {
        let all = (0..u16::try_from(features.len()).expect("数")).collect();
        let default = Some(LangSys { required: None, features: all });
        LayoutSpec {
            scripts: vec![Script { tag: *b"DFLT", default, langs: Vec::new() }],
            features: features.to_vec(),
            lookups,
            variations: Vec::new(),
        }
    }

    pub fn build(&self, gpos: bool) -> Vec<u8> {
        let script = |s: &Script| {
            let n = Node::new().link(s.default.as_ref().map(LangSys::build)).count(s.langs.len());
            s.langs.iter().fold(n, |n, l| n.tag(&l.0).link(Some(l.1.build()))).build()
        };
        let feature =
            |lookups: &Vec<u16>| lookups.iter().fold(Node::new().u16(0).count(lookups.len()), |n, &l| n.u16(l)).build();
        let n = Node::new().count(self.scripts.len());
        let scripts = self.scripts.iter().fold(n, |n, s| n.tag(&s.tag).link(Some(script(s)))).build();
        let n = Node::new().count(self.features.len());
        let features = self.features.iter().fold(n, |n, f| n.tag(&f.0).link(Some(feature(&f.1)))).build();
        let n = Node::new().count(self.lookups.len());
        let lookups = self.lookups.iter().fold(n, |n, l| n.link(Some(l.build(gpos)))).build();
        let varied = !self.variations.is_empty();
        let n = Node::new().u16(1).u16(u16::from(varied)).link(Some(scripts)).link(Some(features)).link(Some(lookups));
        if !varied {
            return n.build();
        }
        let set = |c: &Vec<(u16, i16, i16)>| {
            let one = |c: &(u16, i16, i16)| Node::new().u16(1).u16(c.0).i16(c.1).i16(c.2).build();
            c.iter().fold(Node::new().count(c.len()), |n, c| n.link32(Some(one(c)))).build()
        };
        let swap = |s: &Vec<(u16, Vec<u16>)>| {
            let n = Node::new().u16(1).u16(0).count(s.len());
            s.iter().fold(n, |n, s| n.u16(s.0).link32(Some(feature(&s.1)))).build()
        };
        let n2 = Node::new().u16(1).u16(0).u32(u32::try_from(self.variations.len()).expect("数"));
        let rows = self.variations.iter().fold(n2, |n, r| {
            n.link32((!r.conditions.is_empty()).then(|| set(&r.conditions))).link32(Some(swap(&r.swaps)))
        });
        n.link32(Some(rows.build())).build()
    }
}

/// GDEF（中身のあるものだけを書く）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GdefSpec {
    /// 字形の分類（1 基本・2 合字・3 記号・4 部品）
    pub classes: Option<Classes>,
    pub mark_classes: Option<Classes>,
    pub mark_sets: Option<Vec<Cover>>,
    /// 差分の置き場（[`super::var_store`]）
    pub store: Option<Vec<u8>>,
}

impl GdefSpec {
    pub fn build(&self) -> Vec<u8> {
        let minor = if self.store.is_some() { 3 } else { 2 };
        let sets =
            |s: &Vec<Cover>| s.iter().fold(Node::new().u16(1).count(s.len()), |n, c| n.link32(Some(c.build()))).build();
        let n = Node::new()
            .u16(1)
            .u16(minor)
            .link(self.classes.as_ref().map(Classes::build))
            .u16(0)
            .u16(0)
            .link(self.mark_classes.as_ref().map(Classes::build))
            .link(self.mark_sets.as_ref().map(sets));
        if self.store.is_some() { n.link32(self.store.clone()).build() } else { n.build() }
    }
}

/// `kern` の副表の組の値。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KernPairs {
    /// 形 0（組の順）
    Sorted(Vec<(u16, u16, i16)>),
    /// 形 2（左の分類・右の分類・行ごとの値。分類は 0 から）
    Classes(Classes, Classes, Vec<Vec<i16>>),
    /// 形の番号と、副表の頭（6 バイト）から後ろのそのままのバイト列
    Raw(u8, Vec<u8>),
}

/// `kern` の形 2 の中身：左の表・右の表（初めの字形と、そこから順に並ぶ値。値は、副表の頭からの位置の片割れ）・組の値（14 から並ぶ）。
pub fn kern_offsets(left: (u16, &[u16]), right: (u16, &[u16]), values: &[i16]) -> KernPairs {
    let at = |n: usize| u16::try_from(n).expect("位置");
    let table = |t: (u16, &[u16])| t.1.iter().fold(Be::new().u16(t.0).u16(at(t.1.len())), |b, &v| b.u16(v)).0;
    let (l, r) = (table(left), table(right));
    let left_at = 14 + values.len() * 2;
    let head = Be::new().u16(0).u16(at(left_at)).u16(at(left_at + l.len())).u16(14);
    KernPairs::Raw(2, values.iter().fold(head, |b, &v| b.i16(v)).bytes(&l).bytes(&r).0)
}

/// `kern` の形 3 の中身：字形ごとの左右の分類（同じ長さ）・値・分類の組ごとの値の番号（`columns` ずつ）。
pub fn kern_indexed(left: &[u8], right: &[u8], values: &[i16], columns: u8, index: &[u8]) -> KernPairs {
    let small = |n: usize| u8::try_from(n).expect("数");
    let rows = if columns == 0 { 0 } else { index.len() / usize::from(columns) };
    let head = Be::new().u16(u16::try_from(left.len()).expect("数"));
    let head = head.bytes(&[small(values.len()), small(rows), columns, 0]);
    KernPairs::Raw(3, values.iter().fold(head, |b, &v| b.i16(v)).bytes(left).bytes(right).bytes(index).0)
}

/// `kern`（OpenType の形）の副表：旗（横書きなら 1）と組の値。
pub type KernSub = (u8, KernPairs);

/// `kern` 表（版 0）。
pub fn kern(subs: &[KernSub]) -> Vec<u8> {
    let count = |n: usize| u16::try_from(n).expect("数");
    let mut out = Be::new().u16(0).u16(count(subs.len()));
    for (flags, pairs) in subs {
        let (format, body) = match pairs {
            KernPairs::Sorted(p) => {
                let b = Be::new().u16(count(p.len())).zeros(6);
                (0u16, p.iter().fold(b, |b, p| b.u16(p.0).u16(p.1).i16(p.2)))
            }
            KernPairs::Classes(left, right, rows) => {
                let width = rows.first().map_or(0, Vec::len) * 2;
                let table = |c: &Classes, value: &dyn Fn(u16) -> u16| {
                    let (first, last) = (c.list.first().map_or(0, |x| x.0), c.list.last().map_or(0, |x| x.0));
                    let n = if c.list.is_empty() { 0 } else { last - first + 1 };
                    (first..first + n).fold(Be::new().u16(first).u16(n), |b, g| b.u16(value(c.get(g)))).0
                };
                // 副表の頭 6・形 2 の頭 8 のあとに、値・左・右
                let array = 14;
                let values = rows.iter().flatten().fold(Be::new(), |b, &v| b.i16(v)).0;
                let l = table(left, &|c| count(array + usize::from(c) * width));
                let r = table(right, &|c| c * 2);
                let left_at = array + values.len();
                let b = Be::new().u16(count(width)).u16(count(left_at)).u16(count(left_at + l.len())).u16(count(array));
                (2, b.bytes(&values).bytes(&l).bytes(&r))
            }
            KernPairs::Raw(form, body) => (u16::from(*form), Be::new().bytes(body)),
        };
        // 長さの欄は 2 バイト（大きな副表では桁が落ちる。実際の書体もそう書く）
        let length = (body.len() + 6) as u16;
        out = out.u16(0).u16(length).u16(format << 8 | u16::from(*flags)).bytes(&body.0);
    }
    out.0
}

/// 組版の表をひとまとめにした書体の中身。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Spec {
    pub gdef: Option<GdefSpec>,
    pub gsub: Option<LayoutSpec>,
    pub gpos: Option<LayoutSpec>,
    pub kern: Vec<KernSub>,
}

impl Spec {
    /// `font` に表を足す。
    pub fn tables(&self, mut font: FontBuilder) -> FontBuilder {
        if let Some(g) = &self.gdef {
            font = font.table(b"GDEF", g.build());
        }
        for (tag, t, gpos) in [(b"GSUB", &self.gsub, false), (b"GPOS", &self.gpos, true)] {
            if let Some(t) = t {
                font = font.table(tag, t.build(gpos));
            }
        }
        if self.kern.is_empty() { font } else { font.table(b"kern", kern(&self.kern)) }
    }
}

/// 字形 1 から後ろが `chars` の順の書体（字形 0 は `.notdef`。残りは `cmap` にない字形）。送りは 500 と、番号ごとに違う端数。
pub fn lettered(chars: &[char], glyphs: u16) -> FontBuilder {
    let metrics: Vec<(u16, i16)> = (0..glyphs).map(|g| (500 + g * 3, 0)).collect();
    let mut groups: Vec<[u32; 3]> = chars.iter().zip(1u32..).map(|(&c, g)| [c as u32, c as u32, g]).collect();
    groups.sort_unstable();
    FontBuilder::new(1000, &metrics).table(b"cmap", cmap(&[(3, 10, cmap12(12, &groups))]))
}

pub mod hostile;
pub mod random;

#[cfg(test)]
mod tests {
    use super::*;

    /// 手で並べたバイト列と、形ごとに 1 つずつ合う。
    #[test]
    fn builds_the_layouts_of_the_specification() {
        assert_eq!(Cover::of(&[2, 5]).build(), [0, 1, 0, 2, 0, 2, 0, 5]);
        let ranges = Cover { glyphs: vec![2, 3, 5], ranges: true };
        assert_eq!(ranges.build(), [0, 2, 0, 2, 0, 2, 0, 3, 0, 0, 0, 5, 0, 5, 0, 2]);
        assert_eq!(Classes::of(&[(2, 7), (4, 1)]).build(), [0, 1, 0, 2, 0, 3, 0, 7, 0, 0, 0, 1]);
        let ranges = Classes { list: vec![(2, 7), (3, 7), (4, 1)], ranges: true };
        assert_eq!(ranges.build(), [0, 2, 0, 2, 0, 2, 0, 3, 0, 7, 0, 4, 0, 4, 0, 1]);
        let shift = Lookup::new(1, vec![Sub::Shift(Cover::of(&[1]), 3)]);
        assert_eq!(
            shift.build(false),
            [0, 1, 0, 0, 0, 1, 0, 8, 0, 1, 0, 6, 0, 3, 0, 1, 0, 1, 0, 1],
            "lookup の頭 8 バイト・中身 6 バイト・カバレッジ 6 バイト"
        );
        let far = Lookup { extended: true, ..shift };
        assert_eq!(far.build(false)[..16], [0, 7, 0, 0, 0, 1, 0, 8, 0, 1, 0, 1, 0, 0, 0, 8]);
        // 同じ中身の子は 1 つ
        let twice = Node::new().link(Some(vec![9])).link(Some(vec![9])).build();
        assert_eq!(twice, [0, 4, 0, 4, 9]);
    }
}
