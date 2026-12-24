//! `var()` のある SVG と、値を直に書いた同じ絵の SVG の組を作る生成器（ファズの `subst` と、種を固定した試験。M7 の単位 V）。
//!
//! バイト列を選択の並びに読み替えて、カスタムプロパティ（輪・代わりの値・全体の言葉・`!important`）・規則・`use` の入れ子・
//! グラデーションの `href` の鎖・長さの属性のある小さな文書を作る。値を直に書いた方は、ここで短く書いた素朴な展開（再帰と、写した
//! 文字の並びだけ。覚えも番号も持たない）で求める。2 つの絵は 1 画素も違わないはず。
//!
//! どんなバイト列でも文書になる（尽きたら 0）。同じバイト列からは同じ組。

use std::collections::BTreeMap;
use std::fmt::Write as _;

struct Src<'a> {
    d: &'a [u8],
    i: usize,
}

impl Src<'_> {
    fn below(&mut self, n: usize) -> usize {
        let b = self.d.get(self.i).copied().unwrap_or(0);
        self.i += 1;
        usize::from(b) % n.max(1)
    }

    fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == n - 1
    }

    fn pick(&mut self, xs: &[&'static str]) -> &'static str {
        xs[self.below(xs.len())]
    }
}

const NAMES: [&str; 6] = ["--a", "--b", "--c", "--d", "--e", "--A"];
const COLORS: [&str; 4] = ["red", "lime", "blue", "#fff"];
const LENGTHS: [&str; 5] = ["4", "6px", "30%", "0", "11px"];
const WIDE: [&str; 3] = ["initial", "inherit", "unset"];

/// 値の字句。
#[derive(Clone, Debug)]
enum Tok {
    Text(&'static str),
    Var(usize, Option<Vec<Tok>>),
}

type Value = Vec<Tok>;
/// 展開した字句の並び。
type Flat = Vec<&'static str>;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Prop {
    Custom(usize),
    Fill,
    X,
    Width,
    Stop,
}

#[derive(Clone, Debug)]
struct Decl {
    prop: Prop,
    value: Value,
    important: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Origin {
    Attr,
    Rule,
    Style,
}

#[derive(Clone, Debug)]
enum Kind {
    G,
    Defs,
    Rect,
    Line(Value),
    Use(usize),
    /// 番号・`x2`・`href` の相手・はじめの stop
    Gradient(usize, Option<Value>, Option<usize>, Box<El>),
}

#[derive(Clone, Debug)]
struct El {
    kind: Kind,
    class: Option<usize>,
    style: Vec<Decl>,
    attrs: Vec<Decl>,
    at: (usize, usize),
    /// 部分木の終わり（番号）
    end: usize,
    /// 描く要素の数（`use` の中身も）
    weight: usize,
}

impl El {
    /// 何も書いていない群。
    fn group() -> El {
        El { kind: Kind::G, class: None, style: Vec::new(), attrs: Vec::new(), at: (0, 0), end: 0, weight: 0 }
    }
}

/// 要素の中の、名前ごとの値（ない名前は値なし）と、計算した `fill`・x・width。
#[derive(Clone, Default)]
struct Env {
    vals: BTreeMap<usize, Flat>,
    fill: String,
    /// この要素の計算した x・width（空は初期の値）。子の `inherit` が見る
    size: [String; 2],
}

struct Doc {
    rules: Vec<(Option<usize>, Vec<Decl>)>,
    els: Vec<El>,
    gradients: Vec<usize>,
}

/// `var()` のある文書と、値を直に書いた文書。
pub fn pair(data: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let doc = generate(&mut Src { d: data, i: 0 });
    (doc.written().into_bytes(), doc.plain().into_bytes())
}

// ---- 作る ----

fn generate(s: &mut Src<'_>) -> Doc {
    let mut doc = Doc { rules: Vec::new(), els: Vec::new(), gradients: Vec::new() };
    for k in 0..s.below(4) {
        let class = if s.one_in(4) { None } else { Some(k) };
        // `*` は根の svg と stop にも当たるので、大きさと stop-color は書かない
        let props: &[Prop] =
            if class.is_none() { &[Prop::Fill] } else { &[Prop::Fill, Prop::X, Prop::Width, Prop::Stop] };
        let decls = decls(s, props, 4);
        doc.rules.push((class, decls));
    }
    let style = decls(s, &[], 4);
    doc.els.push(El { style, ..El::group() });
    let n = 3 + s.below(24);
    let mut open = vec![0usize];
    let mut ids: Vec<usize> = Vec::new();
    while doc.els.len() < n {
        // 閉じる
        while open.len() > 1 && s.one_in(3) {
            close(&mut doc, &mut open, &mut ids);
        }
        let mut class = if s.one_in(2) { Some(s.below(3)) } else { None };
        let kind = match s.below(10) {
            0 | 1 => Kind::G,
            2 => Kind::Defs,
            3 => Kind::Line(value(s, Some(false), 2)),
            4..=6 if !ids.is_empty() => {
                let t = ids[s.below(ids.len())];
                if doc.els[t].weight > 150 { Kind::Rect } else { Kind::Use(t) }
            }
            7 if doc.gradients.len() < 3 => {
                let x2 = if s.one_in(3) { None } else { Some(value(s, Some(false), 2)) };
                let k = doc.gradients.len();
                let href = if k > 0 && s.one_in(2) { Some(s.below(k)) } else { None };
                let class = if s.one_in(2) { Some(s.below(3)) } else { None };
                let stop = El { class, style: decls(s, &[Prop::Stop], 3), ..El::group() };
                Kind::Gradient(k, x2, href, Box::new(stop))
            }
            _ => Kind::Rect,
        };
        let props: &[Prop] = match kind {
            Kind::Rect => &[Prop::Fill, Prop::X, Prop::Width],
            Kind::Gradient(..) => &[],
            _ => &[Prop::Fill],
        };
        let weight = match kind {
            Kind::Use(t) => doc.els[t].weight,
            Kind::Rect | Kind::Line(_) => 1,
            _ => 0,
        };
        let i = doc.els.len();
        let inner = matches!(kind, Kind::G | Kind::Defs);
        if let Kind::Gradient(..) = kind {
            class = None;
            doc.gradients.push(i);
        }
        let style = decls(s, props, 3);
        let attrs = if inner || matches!(kind, Kind::Gradient(..)) { Vec::new() } else { attrs(s, props) };
        let at = (s.below(12) * 8, s.below(12) * 8);
        doc.els.push(El { kind, class, style, attrs, at, end: i + 1, weight });
        if inner && open.len() < 7 {
            open.push(i);
        } else {
            if let Some(&p) = open.last() {
                doc.els[p].weight += weight;
            }
            if !matches!(doc.els[i].kind, Kind::Gradient(..)) {
                ids.push(i);
            }
        }
    }
    while !open.is_empty() {
        close(&mut doc, &mut open, &mut ids);
    }
    doc
}

fn close(doc: &mut Doc, open: &mut Vec<usize>, ids: &mut Vec<usize>) {
    let Some(i) = open.pop() else { return };
    doc.els[i].end = doc.els.len();
    ids.push(i);
    if let Some(&p) = open.last()
        && !matches!(doc.els[i].kind, Kind::Defs)
    {
        doc.els[p].weight += doc.els[i].weight;
    }
}

fn decls(s: &mut Src<'_>, props: &[Prop], max: usize) -> Vec<Decl> {
    let mut out = Vec::new();
    for _ in 0..s.below(max + 1) {
        let prop = match s.below(3) {
            0 if !props.is_empty() => props[s.below(props.len())],
            _ => Prop::Custom(s.below(NAMES.len())),
        };
        let kind = match prop {
            Prop::Custom(_) => None,
            Prop::Fill | Prop::Stop => Some(true),
            Prop::X | Prop::Width => Some(false),
        };
        out.push(Decl { prop, value: value(s, kind, 3), important: s.one_in(8) });
    }
    out
}

fn attrs(s: &mut Src<'_>, props: &[Prop]) -> Vec<Decl> {
    let mut out = Vec::new();
    for &prop in props {
        if s.one_in(2) {
            let mut v = value(s, Some(prop == Prop::Fill), 2);
            // 図形の長さの属性に直に書いた inherit は、sumie は受け継ぎ、Chrome は読まない（`var()` の前からある差）
            if prop != Prop::Fill && matches!(v[..], [Tok::Text("inherit")]) {
                v = vec![Tok::Text("0")];
            }
            out.push(Decl { prop, value: v, important: false });
        } else if prop == Prop::Width {
            // 多くの図形が見えるように
            out.push(Decl { prop, value: vec![Tok::Text("6px")], important: false });
        }
    }
    out
}

/// 値（`color` は色の値か長さの値か。None はどちらも）。
fn value(s: &mut Src<'_>, color: Option<bool>, depth: usize) -> Value {
    let plain = |s: &mut Src<'_>| -> &'static str {
        let color = color.unwrap_or_else(|| s.one_in(2));
        match s.below(16) {
            15 => s.pick(&WIDE),
            14 if color => s.pick(&["url(#g0)", "url(#g1)", "url(#g2)"]),
            13 => s.pick(&["red", "4"]),
            _ if color => s.pick(&COLORS),
            _ => s.pick(&LENGTHS),
        }
    };
    let var = |s: &mut Src<'_>| -> Tok {
        let name = s.below(NAMES.len());
        let fallback = if s.one_in(2) && depth > 0 { Some(value(s, color, depth - 1)) } else { None };
        Tok::Var(name, fallback)
    };
    match s.below(12) {
        0..=2 => vec![Tok::Text(plain(s))],
        3..=8 => vec![var(s)],
        // 2 つに分けた値（片方が空なら通る）
        9 => vec![var(s), var(s)],
        // 成分を分けた色
        10 => {
            let part = |s: &mut Src<'_>| if s.one_in(2) { var(s) } else { Tok::Text("9") };
            let gap = if s.one_in(2) { None } else { Some(Tok::Text(",")) };
            let mut v = vec![Tok::Text("rgb("), part(s)];
            v.extend(gap.clone());
            v.push(part(s));
            v.extend(gap);
            v.extend([part(s), Tok::Text(")")]);
            v
        }
        _ => Vec::new(),
    }
}

// ---- 書く ----

fn text_of(v: &Value, out: &mut String) {
    for (k, t) in v.iter().enumerate() {
        // `9var(` は 1 つの字句になる
        if k > 0 && matches!(v[k - 1], Tok::Text(_)) {
            out.push(' ');
        }
        match t {
            Tok::Text(x) => out.push_str(x),
            Tok::Var(n, None) => {
                let _ = write!(out, "var({})", NAMES[*n]);
            }
            Tok::Var(n, Some(f)) => {
                let _ = write!(out, "var({},", NAMES[*n]);
                text_of(f, out);
                out.push(')');
            }
        }
    }
}

fn css_of(decls: &[Decl]) -> String {
    let mut out = String::new();
    for d in decls {
        let name = match d.prop {
            Prop::Custom(n) => NAMES[n],
            Prop::Fill => "fill",
            Prop::X => "x",
            Prop::Width => "width",
            Prop::Stop => "stop-color",
        };
        let _ = write!(out, "{name}:");
        text_of(&d.value, &mut out);
        out.push_str(if d.important { " !important;" } else { ";" });
    }
    out
}

const HEAD: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"100\" height=\"100\">";

impl Doc {
    fn written(&self) -> String {
        let mut out = String::from(HEAD);
        out.push_str("<style>");
        for (class, decls) in &self.rules {
            match class {
                Some(k) => {
                    let _ = write!(out, ".k{k}");
                }
                None => out.push('*'),
            }
            let _ = write!(out, "{{{}}}", css_of(decls));
        }
        out.push_str("</style>");
        let mut ends: Vec<(usize, &str)> = Vec::new();
        for (i, e) in self.els.iter().enumerate() {
            while let Some(&(_, tag)) = ends.last().filter(|x| x.0 <= i) {
                let _ = write!(out, "</{tag}>");
                ends.pop();
            }
            let class = e.class.map_or(String::new(), |k| format!(" class=\"k{k}\""));
            let common = format!("id=\"e{i}\"{class} style=\"{}\"", css_of(&e.style));
            let mut attrs = String::new();
            for d in &e.attrs {
                let name = match d.prop {
                    Prop::Fill => "fill",
                    Prop::X => "x",
                    _ => "width",
                };
                let _ = write!(attrs, " {name}=\"");
                text_of(&d.value, &mut attrs);
                attrs.push('"');
            }
            let (x, y) = e.at;
            let _ = match &e.kind {
                Kind::G => write!(out, "<g {common}>"),
                Kind::Defs => write!(out, "<defs {common}>"),
                Kind::Rect => write!(out, "<rect {common} transform=\"translate({x} {y})\" height=\"7\"{attrs}/>"),
                Kind::Line(v) => {
                    let mut x2 = String::new();
                    text_of(v, &mut x2);
                    write!(
                        out,
                        "<line {common} transform=\"translate({x} {y})\" stroke=\"navy\" stroke-width=\"2\" \
                         x2=\"{x2}\"{attrs}/>"
                    )
                }
                Kind::Use(t) => write!(out, "<use {common} href=\"#e{t}\" x=\"{x}\" y=\"{y}\"{attrs}/>"),
                Kind::Gradient(k, x2, href, stop) => {
                    let href = href.map_or(String::new(), |h| format!(" href=\"#g{h}\""));
                    let mut at = String::new();
                    if let Some(v) = x2 {
                        at.push_str(" x2=\"");
                        text_of(v, &mut at);
                        at.push('"');
                    }
                    let class = stop.class.map_or(String::new(), |k| format!(" class=\"k{k}\""));
                    write!(
                        out,
                        "<linearGradient id=\"g{k}\"{href}{at} style=\"{}\"><stop{class} style=\"{}\"/><stop \
                         offset=\"1\" stop-color=\"teal\"/></linearGradient>",
                        css_of(&e.style),
                        css_of(&stop.style)
                    )
                }
            };
            match e.kind {
                Kind::G => ends.push((e.end, "g")),
                Kind::Defs => ends.push((e.end, "defs")),
                _ => {}
            }
        }
        while let Some((_, tag)) = ends.pop() {
            let _ = write!(out, "</{tag}>");
        }
        out.push_str("</svg>");
        out
    }

    // ---- 素朴な展開 ----

    fn plain(&self) -> String {
        let mut out = String::from(HEAD);
        // 根の svg には `*` の規則だけが当たる
        let first = Env { fill: "#000".into(), ..Env::default() };
        let first = self.values(&El::group(), &first);
        let mut body = String::new();
        // グラデーションの場所の値（文書の場所だけ）
        let mut places: Vec<Env> = vec![Env::default(); self.gradients.len()];
        self.draw(0, &first, true, true, &mut body, &mut places);
        for (k, &i) in self.gradients.iter().enumerate() {
            let env = &places[k];
            // 鎖の上で最初に書いてある x2 を、参照する側の値で
            let mut at = Some(i);
            let mut x2 = None;
            while let Some(Kind::Gradient(_, v, href, _)) = at.map(|j| &self.els[j].kind) {
                if v.is_some() {
                    x2 = v.clone();
                    break;
                }
                at = href.map(|h| self.gradients[h]);
            }
            let x2 = x2.map_or("100%".into(), |v| length_attr(&v, env, "100%"));
            let stop = &env.fill;
            let _ = write!(
                out,
                "<linearGradient id=\"g{k}\" x2=\"{x2}\"><stop stop-color=\"{stop}\"/><stop offset=\"1\" \
                 stop-color=\"teal\"/></linearGradient>"
            );
        }
        out.push_str(&body);
        out.push_str("</svg>");
        out
    }

    /// 要素 `i` の部分木を、外の値 `outer` の下で書く（`shown` は描く所か、`own` は文書の場所か）。
    fn draw(&self, i: usize, outer: &Env, shown: bool, own: bool, out: &mut String, places: &mut Vec<Env>) {
        let e = &self.els[i];
        let env = self.values(e, outer);
        let (x, y) = e.at;
        match &e.kind {
            Kind::G | Kind::Defs => {
                let shown = shown && matches!(e.kind, Kind::G);
                let mut k = i + 1;
                while k < e.end {
                    self.draw(k, &env, shown, own, out, places);
                    k = self.els[k].end.max(k + 1);
                }
            }
            Kind::Gradient(k, _, _, stop) => {
                if own {
                    // `fill` の欄に、はじめの stop の色を入れて返す
                    let color = match self.winner(stop, Prop::Stop, &self.values(stop, &env)) {
                        Out::Value(v) => color_of(&v).unwrap_or_default(),
                        _ => "#000".into(),
                    };
                    places[*k] = Env { fill: color, ..env };
                }
            }
            Kind::Use(t) => {
                if !shown {
                    return;
                }
                let x = env.size[0].trim_end_matches(['p', 'x', '%']);
                let x = if x.is_empty() { "0" } else { x };
                let _ = write!(out, "<g transform=\"translate({x} {y})\">");
                // 参照先が defs なら何も描かない
                if !matches!(self.els[*t].kind, Kind::Defs) {
                    self.draw(*t, &env, true, false, out, places);
                }
                out.push_str("</g>");
            }
            Kind::Rect if shown => {
                let [dx, w] = env.size.clone().map(|v| if v.is_empty() { "0".into() } else { v });
                let fill = &env.fill;
                let _ = write!(
                    out,
                    "<rect transform=\"translate({x} {y})\" height=\"7\" x=\"{dx}\" width=\"{w}\" fill=\"{fill}\"/>"
                );
            }
            Kind::Line(v) if shown => {
                let x2 = length_attr(v, &env, "0");
                let _ = write!(
                    out,
                    "<line transform=\"translate({x} {y})\" stroke=\"navy\" stroke-width=\"2\" x2=\"{x2}\"/>"
                );
            }
            _ => {}
        }
    }

    /// 要素 `e` の宣言を弱い順に。
    fn cascade<'a>(&'a self, e: &'a El) -> Vec<(Origin, &'a Decl)> {
        let mut all: Vec<((bool, u8, bool), Origin, &Decl)> = Vec::new();
        for d in &e.attrs {
            all.push(((false, 0, false), Origin::Attr, d));
        }
        for (class, decls) in &self.rules {
            if class.is_none() || *class == e.class {
                all.extend(decls.iter().map(|d| ((d.important, 1, class.is_some()), Origin::Rule, d)));
            }
        }
        all.extend(e.style.iter().map(|d| ((d.important, 2, true), Origin::Style, d)));
        all.sort_by_key(|x| x.0);
        all.into_iter().map(|x| (x.1, x.2)).collect()
    }

    /// 要素 `e` の中の値。
    fn values(&self, e: &El, outer: &Env) -> Env {
        let mut local: BTreeMap<usize, &Value> = BTreeMap::new();
        for (_, d) in self.cascade(e) {
            if let Prop::Custom(n) = d.prop {
                local.insert(n, &d.value);
            }
        }
        let mut x = Solve { local, outer, out: outer.clone(), order: BTreeMap::new(), stack: Vec::new() };
        for n in 0..NAMES.len() {
            if x.local.contains_key(&n) && !x.order.contains_key(&n) {
                x.name(n);
            }
        }
        let mut env = x.out;
        if let Out::Value(v) = self.winner(e, Prop::Fill, &env) {
            env.fill = match v[..] {
                ["initial"] => "#000".into(),
                _ => color_of(&v).unwrap_or_default(),
            };
        }
        env.size = [Prop::X, Prop::Width].map(|p| match self.winner(e, p, &env) {
            Out::Value(v) => v[0].to_string(),
            Out::Inherit => outer.size[usize::from(p == Prop::Width)].clone(),
            // `use` の x は、いちばん弱い宣言（プレゼンテーション属性）でもある
            Out::Absent if p == Prop::X && matches!(e.kind, Kind::Use(_)) => e.at.0.to_string(),
            _ => String::new(),
        });
        env
    }

    /// プロパティ `p` の値（`fill` の `initial` は Value のまま返す）。
    fn winner(&self, e: &El, p: Prop, env: &Env) -> Out {
        let fits = |v: &Flat, origin: Origin, var: bool| match p {
            Prop::Fill | Prop::Stop => color_of(v).is_some_and(|c| p == Prop::Fill || !c.starts_with("url")),
            // 単位のない数：x はどこでも、width は style 属性か、プレゼンテーション属性に直に書いたときだけ
            Prop::X => matches!(v[..], [x] if LENGTHS.contains(&x)),
            Prop::Width => match v[..] {
                ["4"] => origin == Origin::Style || (origin == Origin::Attr && !var),
                [x] => LENGTHS.contains(&x),
                _ => false,
            },
            Prop::Custom(_) => true,
        };
        for (origin, d) in self.cascade(e).into_iter().rev().filter(|x| x.1.prop == p) {
            let var = d.value.iter().any(|t| matches!(t, Tok::Var(..)));
            let flat = expand(&d.value, env);
            if !var {
                let v = flat.unwrap_or_default();
                // 直に書いた壊れた値は、宣言ごと捨てる
                if !(matches!(v[..], [w] if WIDE.contains(&w)) || fits(&v, origin, false)) {
                    continue;
                }
            }
            let v = expand(&d.value, env).unwrap_or_default();
            return match v[..] {
                ["initial"] if p == Prop::Fill => Out::Value(v),
                ["inherit"] => Out::Inherit,
                [w] if WIDE.contains(&w) => Out::Unset,
                _ if fits(&v, origin, var) => Out::Value(v),
                _ => Out::Unset,
            };
        }
        Out::Absent
    }
}

enum Out {
    Value(Flat),
    Inherit,
    /// `unset`（受け継ぐプロパティなら受け継ぐ値、ほかは初期の値）
    Unset,
    /// 生きている宣言がない
    Absent,
}

/// 1 つの要素のカスタムプロパティを解く（Tarjan の強く結ばれた組）。
struct Solve<'a> {
    local: BTreeMap<usize, &'a Value>,
    outer: &'a Env,
    out: Env,
    /// 名前 → 着いた順
    order: BTreeMap<usize, usize>,
    /// 組が決まっていない名前
    stack: Vec<usize>,
}

impl Solve<'_> {
    /// 名前 `n` を解き、着いた中でいちばん早い順を返す。
    fn name(&mut self, n: usize) -> usize {
        let me = self.order.len();
        self.order.insert(n, me);
        self.stack.push(n);
        let mut low = me;
        let mut looped = false;
        let value = self.local[&n];
        let flat = self.substitute(value, n, &mut low, &mut looped);
        match flat {
            None => {
                self.out.vals.remove(&n);
            }
            Some(v) => match v[..] {
                ["initial"] => {
                    self.out.vals.remove(&n);
                }
                ["inherit" | "unset"] => match self.outer.vals.get(&n) {
                    Some(x) => {
                        self.out.vals.insert(n, x.clone());
                    }
                    None => {
                        self.out.vals.remove(&n);
                    }
                },
                _ => {
                    self.out.vals.insert(n, v);
                }
            },
        }
        if low == me {
            let at = self.stack.iter().position(|&x| x == n).unwrap_or(0);
            let group = self.stack.split_off(at);
            if group.len() > 1 || looped {
                for g in group {
                    self.out.vals.remove(&g);
                }
            }
        }
        low
    }

    fn substitute(&mut self, v: &Value, me: usize, low: &mut usize, looped: &mut bool) -> Option<Flat> {
        let mut out = Vec::new();
        let mut ok = true;
        for t in v {
            match t {
                Tok::Text(x) => out.push(*x),
                Tok::Var(n, fallback) => {
                    if self.local.contains_key(n) {
                        if !self.order.contains_key(n) {
                            *low = (*low).min(self.name(*n));
                        }
                        if self.stack.contains(n) {
                            // 輪（代わりの値は見ない）
                            *low = (*low).min(self.order[n]);
                            *looped |= *n == me;
                            ok = false;
                            continue;
                        }
                    }
                    match (self.out.vals.get(n).cloned(), fallback) {
                        (Some(x), _) => out.extend(x),
                        (None, Some(f)) => match self.substitute(f, me, low, looped) {
                            Some(x) => out.extend(x),
                            None => ok = false,
                        },
                        (None, None) => ok = false,
                    }
                }
            }
        }
        ok.then_some(out)
    }
}

/// ふつうの宣言の展開（値が決まったあと）。
fn expand(v: &Value, env: &Env) -> Option<Flat> {
    let mut out = Vec::new();
    for t in v {
        match t {
            Tok::Text(x) => out.push(*x),
            Tok::Var(n, fallback) => match (env.vals.get(n), fallback) {
                (Some(x), _) => out.extend(x),
                (None, Some(f)) => out.extend(expand(f, env)?),
                (None, None) => return None,
            },
        }
    }
    Some(out)
}

/// 塗りの値（色か `url()`）。
fn color_of(v: &Flat) -> Option<String> {
    let part = |x: &str| matches!(x, "9" | "4" | "0" | "30%");
    match v[..] {
        [x] if COLORS.contains(&x) || x.starts_with("url") => Some(x.into()),
        // 参照が引けないときの色
        [x, ref rest @ ..] if x.starts_with("url") => {
            color_of(&rest.to_vec()).filter(|c| !c.starts_with("url")).map(|c| format!("{x} {c}"))
        }
        // コンマで分ける形は、数と % を混ぜられない
        ["rgb(", a, ",", b, ",", c, ")"]
            if [a, b, c].iter().all(|x| part(x) && x.ends_with('%') == a.ends_with('%')) =>
        {
            Some(format!("rgb({a},{b},{c})"))
        }
        ["rgb(", a, b, c, ")"] if [a, b, c].iter().all(|x| part(x)) => Some(format!("rgb({a} {b} {c})")),
        _ => None,
    }
}

/// 長さの属性の値：`var()` のない読めない値は既定の `absent`、使うときに壊れた値は 0。
fn length_attr(v: &Value, env: &Env, absent: &str) -> String {
    let var = v.iter().any(|t| matches!(t, Tok::Var(..)));
    match expand(v, env).as_deref() {
        Some([x]) if LENGTHS.contains(x) => (*x).into(),
        _ if var => "0".into(),
        _ => absent.into(),
    }
}
