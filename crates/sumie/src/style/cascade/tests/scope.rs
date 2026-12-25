//! 範囲（`@scope`）の規則のカスケード。期待の並びは Chrome 159 で測った塗り（要素の順に R・B・G、黒は `.`）。
#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use super::*;

/// `css` を当てた `body` の要素ごとの塗り（受け継ぎを含む。根から文書の順）。`<style>` の親は根。
fn fills(body: &str, css: &str) -> Vec<String> {
    let svg = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" id=\"s\">{body}</svg>");
    let input = svg.as_bytes();
    let b = Budget::new(Stage::Parse, u64::MAX, u64::MAX, &Never);
    let counts = crate::xml::count(input, &Limits::DEFAULT, &b, Stage::Parse).unwrap();
    let doc = crate::xml::build(input, &counts, &Limits::DEFAULT, &b, Stage::Parse).unwrap();
    let mut out: Vec<(u32, String)> = Vec::new();
    let nodes = doc.nodes.as_slice().iter().enumerate().filter(|(_, n)| n.kind == crate::xml::KIND_ELEMENT);
    for ((i, n), row) in nodes.zip(&run(&svg, css)) {
        let fill = row.1.iter().find(|(p, _, _)| p == "fill").map(|(_, v, _)| v.as_str());
        let fill = match fill {
            None | Some("inherit" | "unset") => {
                out.iter().find(|(k, _)| *k == n.parent).map_or("black", |(_, c)| c.as_str())
            }
            Some("initial") => "black",
            Some(x) => x,
        };
        let fill = fill.to_string();
        out.push((i as u32, fill));
    }
    out.into_iter().map(|(_, c)| c).collect()
}

/// [`fills`] の色の 1 字ずつ。
fn marks(body: &str, css: &str) -> String {
    let one = |c: &String| match c.as_str() {
        "red" => 'R',
        "blue" => 'B',
        "green" => 'G',
        "black" => '.',
        x => panic!("{x}"),
    };
    fills(body, css).iter().map(one).collect()
}

#[test]
#[ignore = "調べもの"]
fn dump() {
    let text = std::fs::read_to_string(std::env::var("SCOPE_IN").unwrap()).unwrap();
    let mut out = String::new();
    for line in text.lines() {
        let (body, css) = line.split_once('\t').unwrap();
        let css = css.replace("\\\\", "\\");
        out.push_str(&if std::env::var("SCOPE_RAW").is_ok() {
            fills(body, &css).join(",")
        } else {
            marks(body, &css)
        });
        out.push('\n');
    }
    std::fs::write(std::env::var("SCOPE_OUT").unwrap(), out).unwrap();
}

/// 要素の並びは s・o・p・r・c1・m・c2・c3・c4・q。
const SHAPES: &[(&str, &str)] = &[
    ("@scope (.a){.a{fill:red}}", ".....RRR.."),
    ("@scope (.a){rect{fill:red}}", "....R.RRR."),
    ("@scope (.a){.x rect{fill:red}}", ".........."),
    ("@scope (.a){.x > .a > rect{fill:red}}", ".........."),
    ("@scope (.a){:scope > rect{fill:red}}", "....R.RRR."),
    ("@scope (.a){> rect{fill:red}}", "....R.RRR."),
    ("@scope (.a){+ rect{fill:red}}", ".........."),
    ("@scope (.a){:scope + rect{fill:red}}", ".........."),
    ("@scope (.a){.x :scope rect{fill:red}}", "....R.RRR."),
    ("@scope (.a){#p + :scope rect{fill:red}}", "....R.RRR."),
    ("@scope (.a){& > rect{fill:red}}", "....R.RRR."),
    ("@scope (.a){&{fill:red}}", "...RRRRRR."),
    ("@scope (.a){&.b{fill:red}}", ".....RRR.."),
    ("@scope (.a){.x & rect{fill:red}}", "....R.RRR."),
    ("@scope (.a){.b:scope{fill:red}}", ".....RRR.."),
    ("@scope (.a){.a:not(:scope){fill:red}}", ".....RRR.."),
    ("@scope (.a){g:not(:scope){fill:red}}", ".....RRR.."),
    ("@scope (.a){:is(:scope, .c){fill:red}}", "...RRRRRR."),
    ("@scope (.a){:is(:scope > .c){fill:red}}", "......RRR."),
    ("@scope (.a){:where(:scope) .c{fill:red}}", "......RRR."),
    ("@scope (.a){:scope :scope{fill:red}}", ".........."),
    ("@scope (.a) to (.b){*{fill:red}}", "......R.R."),
    ("@scope (.a) to (> .b){*{fill:red}}", "......R.R."),
    ("@scope (.a) to (:scope > .b){*{fill:red}}", "......R.R."),
    ("@scope (.a) to (& > .b){*{fill:red}}", "......R.R."),
    ("@scope (.a) to (.x .b){*{fill:red}}", "....RRRRR."),
    ("@scope (.a) to (.a){*{fill:red}}", "....R.RRR."),
    ("@scope (.a) to (:scope){*{fill:red}}", ".........."),
    ("@scope (.a) to (.b, .c){*{fill:red}}", ".........."),
    ("@scope (.x, .a){.c{fill:red}}", "......RRR."),
    ("@scope (.a, !){*{fill:red}}", ".........."),
    ("@scope (.a, :foo){*{fill:red}}", ".........."),
    ("@scope (.a) to (:foo){*{fill:red}}", ".........."),
    ("@scope (.a) to (.b, :foo){*{fill:red}}", ".........."),
    ("@scope (){*{fill:red}}", ".........."),
    ("@scope (.a) to (){*{fill:red}}", ".........."),
    ("@scope (> .a){*{fill:red}}", ".........."),
    ("@scope (.a::before){*{fill:red}}", ".........."),
    ("@scope to (.b){*{fill:red}}", ".RRRRRRRRR"),
    ("@scope {rect{fill:red}}", "..R.R.RRRR"),
    ("@scope (.a) foo{*{fill:red}}", ".........."),
    ("@scope .a{*{fill:red}}", ".........."),
    ("@scope (.a) to .b{*{fill:red}}", ".........."),
    ("@scope (.a) (.b){*{fill:red}}", ".........."),
    ("@scope(.a)to(.b){*{fill:red}}", ".........."),
    ("@scope(.a){*{fill:red}}", "....RRRRR."),
    ("@scope/**/(.a)/**/to/**/(.b)/**/{*{fill:red}}", "......R.R."),
    ("@scope (.a){fill:red}", "...RRRRRR."),
    ("@scope (.a){fill:red;rect{fill:blue}}", "...RBRBBB."),
    ("@scope (.a){rect{fill:blue} fill:red}", "...RBRBBB."),
    ("@scope (.a){@media all{rect{fill:red}}}", "....R.RRR."),
    ("@scope (.a){@media all{fill:red}}", ".........."),
    ("@scope (.a){@media print{rect{fill:red}}}", ".........."),
    ("@scope (.a){@supports (fill:red){rect{fill:red}}}", "....R.RRR."),
    ("@media all{@scope (.a){rect{fill:red}}}", "....R.RRR."),
    ("@scope (.a){@layer l{rect{fill:red}}}", "....R.RRR."),
    ("@layer l{@scope (.a){rect{fill:red}}}", "....R.RRR."),
    ("@scope (.x){@scope (.a){rect{fill:red}}}", "....R.RRR."),
    ("@scope (.x){@scope (> .a){rect{fill:red}}}", "....R.RRR."),
    ("@scope (.x){@scope (:scope > .a){rect{fill:red}}}", "....R.RRR."),
    ("@scope (.x){@scope (& > .a){rect{fill:red}}}", "....R.RRR."),
    ("@scope (.a){@scope (.x){rect{fill:red}}}", ".........."),
    ("@scope (.x) to (.a){@scope (.a){rect{fill:red}}}", ".........."),
    ("@scope (.x) to (.b){@scope (.a){rect{fill:red}}}", "........R."),
    ("@scope (.a){@scope (.a){:scope{fill:red}}}", ".....RRR.."),
    ("@scope (.a){@scope {rect{fill:red}}}", ".........."),
    ("@scope (.x){@scope (.a) to (.x .b){*{fill:red}}}", "....RRRRR."),
    (r#"@namespace "http://www.w3.org/2000/svg";@scope (.a){rect{fill:red}}"#, "....R.RRR."),
    ("@scope (foo|g){rect{fill:red}}", ".........."),
    ("@scope (.a){:foo{fill:red}rect{fill:red}}", "....R.RRR."),
    ("@scope (.a);rect{fill:red}", "..R.R.RRRR"),
    ("@scope (.a){@import url(x);rect{fill:red}}", "....R.RRR."),
    (r#"@scope (.a){@namespace foo "x";rect{fill:red}}"#, "....R.RRR."),
    ("@scope (.a){~ rect{fill:red}}", ".........."),
    ("@scope (.a){> .b, > .c{fill:red}}", "....RRRRR."),
    ("@scope (.a){>> rect{fill:red}}", ".........."),
    ("@scope (.a){@media all{fill:red;rect{fill:red}}}", ".........."),
    ("@scope (.a){@media all{rect{fill:red}fill:blue}}", "....R.RRR."),
    ("@scope (.a){@layer q{fill:red}}", ".........."),
    ("@scope (.a){@supports (fill:red){fill:red}}", ".........."),
    ("@scope (.x){@scope (.a){fill:red}}", "...RRRRRR."),
    ("@scope (.x){@media all{@scope (.a){fill:red}}}", "...RRRRRR."),
    ("@scope (.a)to (.b){*{fill:red}}", "......R.R."),
    ("@scope to{*{fill:red}}", ".........."),
    ("@scope (.a) to (.b) to (.c){*{fill:red}}", ".........."),
    ("@scope (.a) to (.b) x{*{fill:red}}", ".........."),
    (r#"@namespace "urn:x";@scope (*|*.a){:scope{fill:red}}"#, ".........."),
    (r#"@namespace "urn:x";@scope (*|*.a){&{fill:red}}"#, ".........."),
    (r#"@namespace "urn:x";@scope (*|*.a){fill:red}"#, "...RRRRRR."),
    (r#"@namespace "urn:x";@scope (*|*.a){*|*:scope{fill:red}}"#, "...RRRRRR."),
    (r#"@namespace "urn:x";@scope (*|*.a){*|*.c{fill:red}}"#, "......RRR."),
    (r#"@namespace "urn:x";@scope (.a){*|*{fill:red}}"#, ".........."),
    (r#"@namespace "urn:x";@scope (*|*.a){.c{fill:red}}"#, ".........."),
    (r#"@namespace "urn:x";@scope (*|*.a){:scope *|*.c{fill:red}}"#, ".........."),
    (r#"@namespace "urn:x";@scope (*|*.a) to (.b){*|*{fill:red}}"#, "....RRRRR."),
    ("@scope (.a){:scope::before{fill:red}}", ".........."),
    ("@scope (.a){rect::before, .c{fill:red}}", "......RRR."),
    ("@scope (.a) to (.b::before){*{fill:red}}", ".........."),
    ("@scope (.a){:is(> rect){fill:red}}", ".........."),
    ("@scope (.a){rect:not(> .b){fill:red}}", ".........."),
    ("@scope (.a){&g{fill:red}}", ".........."),
    ("@scope (.a){g&{fill:red}}", "...RRRRRR."),
    ("@scope (& .a){rect{fill:red}}", "....R.RRR."),
    ("@scope (.a){rect:hover{fill:red}.c{fill:red}}", "......RRR."),
    ("@scope (.a){rect:not(.b){fill:red}}", "......R.R."),
    ("@scope (.a){fill:blue;rect:not(.b){fill:red}}", "...BBBRBR."),
    ("@scope (.a){fill:blue;rect:not(.b){fill:red}stroke:red}", "...BBBRBR."),
    ("@scope (.a){fill:red rect{fill:blue}}", ".........."),
    ("@scope (.a){fill:red rect{fill:blue} rect{fill:blue}}", "....B.BBB."),
    ("@scope (.a){rect;.c{fill:red}}", "......RRR."),
    ("@scope (.a){!;.c{fill:red}}", "......RRR."),
    ("@scope (.a){.b;.c{fill:red}}", "......RRR."),
    ("@scope (.a){@media all{.b;.c{fill:red}}}", ".........."),
    ("@scope (.a){<!-- .c{fill:red}}", ".........."),
    ("@scope (.a){fill:red!important}rect{fill:blue}g{fill:blue}", ".BBRBRBBBB"),
    ("@supports selector(&){rect{fill:red}}", "..R.R.RRRR"),
    ("@supports selector(> a){rect{fill:red}}", ".........."),
    ("@supports selector(:scope){rect{fill:red}}", "..R.R.RRRR"),
    ("@scope (.a){@supports selector(&){rect{fill:red}}}", "....R.RRR."),
    ("@scope (.a){@supports selector(> a){rect{fill:red}}}", ".........."),
    ("> rect{fill:red}", ".........."),
    (":is(&) .c{fill:red}", "......RRR."),
    ("@scope (.a){:root .c{fill:red}}", ".........."),
    ("@scope (:root){.c{fill:red}}", "......RRR."),
    ("@scope (.a){:scope:nth-child(2) .c{fill:red}}", "......RRR."),
    ("@scope (.a){:first-child{fill:red}}", "....R.R..."),
    ("@scope (.a){}rect{fill:red}", "..R.R.RRRR"),
    ("@scope (.a){rect{fill:red}", "....R.RRR."),
    ("@scope (.a){fill:red", "...RRRRRR."),
    ("@scope (.a", ".........."),
    ("@scope (.x){@scope to (.b){*{fill:red}}}", ".........."),
    ("@scope (.x){@scope {rect{fill:red}}}", ".........."),
    ("@scope (:root){@scope {rect{fill:red}}}", "..R.R.RRRR"),
    ("@scope (:root){@scope (:scope){rect{fill:red}}}", "..R.R.RRRR"),
    ("@scope (:root){@scope (&){rect{fill:red}}}", "..R.R.RRRR"),
    ("@scope (.a){@scope (&){rect{fill:red}}}", "....R.RRR."),
    ("@scope (.a){@scope (:scope.b){rect{fill:red}}}", "......RR.."),
    ("@scope (.x){@scope (.a:not(:scope)){rect{fill:red}}}", "....R.RRR."),
    ("@scope (.a){rect{fill:blue}}@import url(x);.c{fill:red}", "....B.RRR."),
    (r#"@scope (!){rect{fill:blue}}@namespace "urn:x";rect{fill:red}"#, ".........."),
    (r#"@scope (.zz){rect{fill:blue}}@namespace "urn:x";rect{fill:red}"#, "..R.R.RRRR"),
    (r#"@sc\6fpe (.a) \74o (.b){*{fill:red}}"#, "......R.R."),
    ("@scope (  .a  )  to  (  .b  )  {*{fill:red}}", "......R.R."),
    ("@scope (.a,){*{fill:red}}", ".........."),
    ("@scope (.a) to [.b]{*{fill:red}}", ".........."),
    ("@scope (.a){;;;rect{fill:red};;.b{fill:blue}}", "....BBRBR."),
    ("@scope (.a){@foo;rect{fill:red}@bar{x{}}.c{fill:blue}}", "....R.BBB."),
    (r#"@scope (.a){@charset "x";rect{fill:red}}"#, "....R.RRR."),
    ("@scope (.a){:is(:scope!,.b){fill:red}}", "....RRRR.."),
    ("@scope (.a){:is(.b,:foo(:scope)){fill:red}}", "....RRRR.."),
    ("@scope (.a){:where(&!,.c){fill:red}}", "......RRR."),
    ("@scope (.a){:-webkit-any(:scope,.b){fill:red}}", "...RRRRRR."),
    ("@scope (.x:has(rect), .a){.c{fill:red}}", "......RRR."),
    ("@scope (.a){fill:red;;fill:blue!important}", "...BBBBBB."),
    ("@scope (.a){--> .c{fill:red}}", ".........."),
    ("@scope (.a){fill:(}) ;.c{fill:red}}", "......RRR."),
    ("@scope (.a){fill:{};.c{fill:red}}", "......RRR."),
    ("@scope (.a){fill:red;foo:{a};.c{fill:blue}}", "...RRRBBB."),
    ("@scope (.a){--x:{a:b};.c{fill:blue}}", "......BBB."),
    ("@scope (.a){--x:hover{a:b}.c{fill:blue};fill:red}", "...RRRRRR."),
    ("@scope (.a){.c{fill:blue};.b{fill:red}}", "....RRBRB."),
    ("@scope (.a){rect :not(.b){fill:red}}", ".........."),
    ("@scope (.a){rect: not(.b){fill:red} .c{fill:blue}}", "......BBB."),
    (r#"@scope (.a){rect[x=";"], .c{fill:red}}"#, "......RRR."),
    ("@scope (.a){:is(.b;.c), .c{fill:red}.b{fill:blue}}", "....BBRBR."),
    ("@scope (.a){@media all;.c{fill:red}}", "......RRR."),
    ("@scope (.a){@scope (.b);.c{fill:red}}", "......RRR."),
    ("@scope (.a){@scope (!){.c{fill:red}}.b{fill:blue}}", "....BBBB.."),
    ("@scope (.a){@layer x;.c{fill:red}}", "......RRR."),
    ("@scope (.a){:where(:scope){fill:blue}fill:red}", "...RRRRRR."),
    ("@scope (.a){fill:red;:where(:scope){fill:blue}}", "...BBBBBB."),
    ("@scope (.a){fill:red;.zz{}fill:blue}", "...BBBBBB."),
];

/// いちばん下の要素（`.t`）の塗り。
const STRENGTH: &[(&str, &str)] = &[
    ("@scope (.r){.t{fill:red}} @scope (.m){.t{fill:blue}}", "B"),
    ("@scope (.m){.t{fill:blue}} @scope (.r){.t{fill:red}}", "B"),
    ("@scope (.m){rect{fill:blue}} @scope (.r){.t{fill:red}}", "R"),
    ("@scope (.m){.t{fill:blue}} @scope (.r){:scope .t{fill:red}}", "R"),
    ("@scope (.m){.t{fill:blue}} @scope (.r){& .t{fill:red}}", "B"),
    ("@scope (.m){.t{fill:blue}} @scope (#r){.t{fill:red}}", "B"),
    ("@scope (.m){.t{fill:blue!important}} @scope (.r){.t{fill:red!important}}", "B"),
    ("@scope (.m){.t{fill:blue}} @scope (.r){.t{fill:red!important}}", "R"),
    ("@scope (.m){.t{fill:blue}} .t{fill:red}", "B"),
    (".t{fill:red} @scope (.m){.t{fill:blue}}", "B"),
    (".t{fill:red!important} @scope (.m){.t{fill:blue!important}} .t{fill:red!important}", "B"),
    ("@layer a,b; @layer b{@scope (.r){.t{fill:red}}} @layer a{@scope (.m){.t{fill:blue}}}", "R"),
    ("@layer a{@scope (.m){.t{fill:blue}}} .t{fill:red}", "R"),
    ("@layer a,b; @layer b{@scope (.m){.t{fill:red!important}}} @layer a{@scope (.r){.t{fill:blue!important}}}", "B"),
    ("@scope (.m){.t{fill:blue}} @scope (.m){.t{fill:red}}", "R"),
    ("@scope (.o){.t{fill:red}} @scope (.r){.t{fill:blue}}", "R"),
    ("@scope (.r){.t{fill:blue}} @scope (.o){.t{fill:red}} @scope (.r){.t{fill:blue}}", "R"),
    ("@scope (.o) to (:scope > #z){.t{fill:red}} @scope (.r){.t{fill:blue}}", "B"),
    ("@scope (.o){:scope > .r .t{fill:red}} @scope (.r){:scope .t{fill:blue}} @scope (.r){.t.t{fill:green}}", "R"),
    ("@scope (.o){.t, :scope > .r .t{fill:red}} @scope (.r){.t.t{fill:blue}}", "R"),
    ("@scope (.o){.t, :scope > .r .t{fill:red}} @scope (.m){:scope .t{fill:blue}}", "R"),
    ("@scope (.o){.t, :scope > .r .t{fill:red}} @scope (.m){.t.t{fill:blue}}", "R"),
    ("@scope (.o){@scope (.r){.t{fill:red}}} @scope (.m){.t{fill:blue}}", "B"),
    ("@scope (.m){.t{fill:blue}} @scope (.r){@scope (.m){.t{fill:red}}}", "R"),
    ("@scope (.m){@scope(#z){.t{fill:blue}}} @scope (.m){.t{fill:red}}", "B"),
    ("@scope (.m){.t{fill:blue}}", "B"),
    ("@scope (.t){:scope{fill:blue}} .t.t{fill:red}", "R"),
    ("@scope (.t){:scope{fill:blue}} @scope(#z){.t{fill:red}}", "B"),
    ("@scope (.t){&{fill:blue}} rect{fill:red}", "R"),
    ("@scope (.t){fill:blue} *{fill:red}", "B"),
    ("@scope (.t){fill:blue} @scope(#z){*{fill:red}}", "B"),
    ("@scope (.m){#z{fill:blue}} @scope (.r){.t{fill:inherit}}", "B"),
    ("@scope (.r){& & .t{fill:red}}", "."),
    ("@scope (.r){&&& .t{fill:red}} @scope (.m){.t{fill:blue}}", "B"),
    ("@scope (.r){:is(:scope) .t{fill:red}} @scope (.m){.t{fill:blue}}", "R"),
    ("@scope (.r){:where(:scope) .t{fill:red}} @scope (.m){.t{fill:blue}}", "B"),
    ("@scope (.r){> .m .t{fill:red}} @scope (.m){.t.t{fill:blue}}", "B"),
    ("@scope (.r){> .m .t{fill:red}} @scope (.m){> * > .t{fill:blue}}", "R"),
];

/// Chrome 159 で測った形のとおりに当たる。
#[test]
fn shapes_match_chrome() {
    let body = "<g id=\"o\" class=\"x\"><rect id=\"p\"/><g id=\"r\" class=\"a\"><rect id=\"c1\" class=\"b\"/>\
        <g id=\"m\" class=\"b a\"><rect id=\"c2\" class=\"c\"/><rect id=\"c3\" class=\"b c\"/></g><rect id=\"c4\" class=\"c\"/></g>\
        <rect id=\"q\" class=\"b\"/></g>";
    for (css, want) in SHAPES {
        assert_eq!(marks(body, css), *want, "{css}");
    }
    let body = "<g id=\"o\" class=\"o\"><g id=\"r\" class=\"r\"><g id=\"m\" class=\"m o\"><g id=\"z\">\
        <rect id=\"t\" class=\"t\"/></g></g></g></g>";
    for (css, want) in STRENGTH {
        assert!(marks(body, css).ends_with(want), "{css}");
    }
}

/// 単純な選択子（模型）。
enum Sim {
    Class(u32),
    Id(u32),
    First,
    Scope,
    Amp,
    Not(Vec<Sel>),
    Is(Vec<Sel>),
    Where(Vec<Sel>),
}

/// 選択子（模型）：（左との結合子、型、単純な選択子）の並び。最初の結合子は、書き出しの相対の結合子（なければ空白）。
struct Sel(Vec<(char, &'static str, Vec<Sim>)>);

enum Item {
    Rule(Vec<Sel>, u32),
    Bare(u32),
    /// 根（なければ `<style>` の親）・限り・中身
    Scope(Option<Vec<Sel>>, Option<Vec<Sel>>, Vec<Item>),
}

/// 要素（模型）。
struct El {
    parent: Option<usize>,
    name: &'static str,
    class: Vec<u32>,
}

impl Sel {
    fn has_scope(&self) -> bool {
        self.0.iter().flat_map(|p| &p.2).any(|s| match s {
            Sim::Scope | Sim::Amp => true,
            Sim::Not(v) | Sim::Is(v) | Sim::Where(v) => v.iter().any(Sel::has_scope),
            _ => false,
        })
    }

    fn spec(&self) -> (u32, u32, u32) {
        let mut out = (0, 0, 0);
        for (_, ty, sims) in &self.0 {
            out.2 += u32::from(!ty.is_empty() && *ty != "*");
            for s in sims {
                let x = match s {
                    Sim::Class(_) | Sim::First | Sim::Scope => (0, 1, 0),
                    Sim::Id(_) => (1, 0, 0),
                    Sim::Amp | Sim::Where(_) => (0, 0, 0),
                    Sim::Not(v) | Sim::Is(v) => v.iter().map(Sel::spec).max().unwrap(),
                };
                out = (out.0 + x.0, out.1 + x.1, out.2 + x.2);
            }
        }
        out
    }

    fn text(&self, scoped: bool) -> String {
        let mut s = String::new();
        for (k, (comb, ty, sims)) in self.0.iter().enumerate() {
            if k > 0 || (scoped && *comb != ' ') {
                s.push(' ');
                s.push(*comb);
                s.push(' ');
            }
            s.push_str(ty);
            for x in sims {
                match x {
                    Sim::Class(c) => s.push_str(&format!(".c{c}")),
                    Sim::Id(i) => s.push_str(&format!("#i{i}")),
                    Sim::First => s.push_str(":first-child"),
                    Sim::Scope => s.push_str(":scope"),
                    Sim::Amp => s.push('&'),
                    Sim::Not(v) => s.push_str(&format!(":not({})", list(v, false))),
                    Sim::Is(v) => s.push_str(&format!(":is({})", list(v, false))),
                    Sim::Where(v) => s.push_str(&format!(":where({})", list(v, false))),
                }
            }
        }
        s
    }
}

fn list(v: &[Sel], scoped: bool) -> String {
    v.iter().map(|s| s.text(scoped)).collect::<Vec<_>>().join(", ")
}

/// 木と選択子の当たり（定義のとおり右から左へ、あり得る要素をすべて試す）。
struct Model<'a>(&'a [El]);

impl Model<'_> {
    fn left(&self, comb: char, e: usize) -> Vec<usize> {
        let before = |x: &usize| self.0[*x].parent == self.0[e].parent && self.0[e].parent.is_some();
        match comb {
            '>' => self.0[e].parent.into_iter().collect(),
            '+' => (0..e).rev().find(before).into_iter().collect(),
            '~' => (0..e).filter(before).collect(),
            _ => std::iter::successors(self.0[e].parent, |p| self.0[*p].parent).collect(),
        }
    }

    fn simple(&self, s: &Sim, e: usize, root: usize) -> bool {
        match s {
            Sim::Class(c) => self.0[e].class.contains(c),
            Sim::Id(i) => e == *i as usize,
            Sim::First => self.left('+', e).is_empty(),
            Sim::Scope | Sim::Amp => e == root,
            Sim::Not(v) => !v.iter().any(|s| self.hit(s, s.0.len(), e, root)),
            Sim::Is(v) | Sim::Where(v) => v.iter().any(|s| self.hit(s, s.0.len(), e, root)),
        }
    }

    /// `s` の左の `n` 個の複合が `e` に当たるか。
    fn hit(&self, s: &Sel, n: usize, e: usize, root: usize) -> bool {
        let (_, ty, sims) = &s.0[n - 1];
        if !(ty.is_empty() || *ty == "*" || *ty == self.0[e].name) || !sims.iter().all(|x| self.simple(x, e, root)) {
            return false;
        }
        n == 1 || self.left(s.0[n - 1].0, e).into_iter().any(|x| self.hit(s, n - 1, x, root))
    }

    /// `@scope` の中の選択子：`:scope`・`&` がないか、結合子で書き出したものは `:scope` を左に補う。
    fn scoped(&self, s: &Sel, e: usize, root: usize) -> bool {
        if s.0[0].0 == ' ' && s.has_scope() {
            return self.hit(s, s.0.len(), e, root);
        }
        // 左端の複合に当たる要素を決めてたどる
        let mut at = vec![e];
        for k in (0..s.0.len()).rev() {
            let (comb, ty, sims) = &s.0[k];
            at.retain(|x| {
                (ty.is_empty() || *ty == "*" || *ty == self.0[*x].name) && sims.iter().all(|y| self.simple(y, *x, root))
            });
            at = at.iter().flat_map(|x| self.left(*comb, *x)).collect();
        }
        at.contains(&root)
    }

    fn any(&self, v: &[Sel], e: usize, root: Option<usize>) -> bool {
        v.iter().any(|s| match root {
            Some(r) => self.scoped(s, e, r),
            None => self.hit(s, s.0.len(), e, 0),
        })
    }

    fn above(&self, e: usize) -> impl Iterator<Item = usize> {
        std::iter::successors(Some(e), |p| self.0[*p].parent)
    }

    /// 要素 `e` に当たる規則の（詳細度・近さ・順・印）を `out` に足す。`at` は範囲の根と、範囲に入る要素。
    fn walk(&self, items: &[Item], at: Option<(usize, &[bool])>, e: usize, out: &mut Vec<((u32, u32, u32), i64, u32)>) {
        let root = at.map(|x| x.0);
        let inside = at.is_none_or(|x| x.1[e]);
        let near = root.map_or(i64::MIN, |r| -(self.above(e).take_while(|x| *x != r).count() as i64));
        for item in items {
            match item {
                Item::Rule(v, id) if inside => {
                    for s in v {
                        if self.any(std::slice::from_ref(s), e, root) {
                            out.push((s.spec(), near, *id));
                        }
                    }
                }
                Item::Bare(id) if inside && root == Some(e) => out.push(((0, 0, 0), near, *id)),
                Item::Rule(..) | Item::Bare(_) => {}
                Item::Scope(start, limit, inner) => {
                    for r in 0..self.0.len() {
                        let start = start.as_ref().map_or(r == 0, |v| self.any(v, r, root));
                        if !start || at.is_some_and(|x| !x.1[r]) {
                            continue;
                        }
                        let cut = |x: usize| limit.as_ref().is_some_and(|v| self.any(v, x, Some(r)));
                        let set: Vec<bool> = (0..self.0.len())
                            .map(|x| {
                                at.is_none_or(|a| a.1[x])
                                    && self.above(x).any(|y| y == r)
                                    && !self.above(x).take_while(|y| Some(*y) != self.0[r].parent).any(cut)
                            })
                            .collect();
                        self.walk(inner, Some((r, &set)), e, out);
                    }
                }
            }
        }
    }
}

/// 種つきの乱数（ChaCha8）で形を作る。
struct Gen(sumie_testkit::chacha::ChaCha, u32);

impl Gen {
    fn n(&mut self, n: u32) -> u32 {
        self.0.next_u32() % n
    }

    fn sims(&mut self, scoped: bool, deep: u32) -> Vec<Sim> {
        let mut out = Vec::new();
        for _ in 0..[1, 1, 2][self.n(3) as usize] {
            out.push(match self.n(20) {
                0..=8 => Sim::Class(self.n(3)),
                9 => Sim::Id(self.n(6)),
                10 => Sim::First,
                11..=14 if scoped => Sim::Scope,
                15 if scoped => Sim::Amp,
                16 if deep < 2 => Sim::Not(self.sels(scoped, deep + 1, false)),
                17 if deep < 2 => Sim::Is(self.sels(scoped, deep + 1, false)),
                18 if deep < 2 => Sim::Where(self.sels(scoped, deep + 1, false)),
                _ => Sim::Class(self.n(3)),
            });
        }
        out
    }

    fn sels(&mut self, scoped: bool, deep: u32, relative: bool) -> Vec<Sel> {
        (0..1 + self.n(4) / 3)
            .map(|_| {
                let parts = (0..1 + self.n(3)).map(|k| {
                    let comb = [' ', ' ', '>', '+', '~'][self.n(5) as usize];
                    let comb = if k == 0 && (!relative || self.n(4) > 0) { ' ' } else { comb };
                    (comb, ["", "", "g", "rect", "*"][self.n(5) as usize], self.sims(scoped, deep))
                });
                Sel(parts.collect())
            })
            .collect()
    }

    fn items(&mut self, scoped: bool, deep: u32) -> Vec<Item> {
        let mut out = Vec::new();
        for _ in 0..1 + self.n(3) {
            let x = self.n(10);
            if deep < 3 && x < if scoped { 3 } else { 7 } {
                let start = (self.n(8) > 0).then(|| self.sels(scoped, 0, scoped));
                let limit = (self.n(5) < 2).then(|| self.sels(true, 0, true));
                out.push(Item::Scope(start, limit, self.items(true, deep + 1)));
                continue;
            }
            self.1 += 1;
            let id = self.1;
            out.push(if scoped && x < 5 { Item::Bare(id) } else { Item::Rule(self.sels(scoped, 0, scoped), id) });
        }
        out
    }

    fn tree(&mut self) -> Vec<El> {
        let mut out = vec![El { parent: None, name: "svg", class: Vec::new() }];
        for k in 1..4 + self.n(10) as usize {
            // 最後の要素か、その祖先の子（行きがけの順）
            let mut p = k - 1;
            for _ in 0..self.n(3) {
                p = out[p].parent.unwrap_or(0);
            }
            let class = (0..3).filter(|_| self.n(3) == 0).collect();
            out.push(El { parent: Some(p), name: if self.n(2) == 0 { "g" } else { "rect" }, class });
        }
        out
    }
}

fn css_of(items: &[Item], scoped: bool, out: &mut String) {
    for item in items {
        match item {
            Item::Rule(v, id) => out.push_str(&format!("{} {{ fill: #{id:06x} }} ", list(v, scoped))),
            Item::Bare(id) => out.push_str(&format!("fill: #{id:06x}; ")),
            Item::Scope(start, limit, inner) => {
                out.push_str("@scope ");
                if let Some(v) = start {
                    out.push_str(&format!("({}) ", list(v, scoped)));
                }
                if let Some(v) = limit {
                    out.push_str(&format!("to ({}) ", list(v, true)));
                }
                out.push_str("{ ");
                css_of(inner, true, out);
                out.push_str("} ");
            }
        }
    }
}

/// 木の文書（要素の番号は id）。
fn svg_of(tree: &[El], k: usize) -> String {
    let e = &tree[k];
    let class: Vec<String> = e.class.iter().map(|c| format!("c{c}")).collect();
    let kids: String = (0..tree.len()).filter(|x| tree[*x].parent == Some(k)).map(|x| svg_of(tree, x)).collect();
    let ns = if k == 0 { " xmlns=\"http://www.w3.org/2000/svg\"" } else { "" };
    format!("<{}{ns} id=\"i{k}\" class=\"{}\">{kids}</{}>", e.name, class.join(" "), e.name)
}

/// 乱数の `@scope` の並びが、定義のとおりの模型と同じ規則を選ぶ。
#[test]
fn random_scopes_match_a_model() {
    let runs = std::env::var("SUMIE_SCOPE_RUNS").ok().and_then(|v| v.parse().ok()).unwrap_or(1500);
    for seed in 0..runs {
        let mut g = Gen(sumie_testkit::chacha::ChaCha::from_u64(seed), 0);
        let tree = g.tree();
        let items = g.items(false, 0);
        let mut css = String::new();
        css_of(&items, false, &mut css);
        let svg = svg_of(&tree, 0);
        let rows = run(&svg, &css);
        let model = Model(&tree);
        for e in 0..tree.len() {
            let mut hits = Vec::new();
            model.walk(&items, None, e, &mut hits);
            let want = hits.iter().max().map(|h| format!("#{:06x}", h.2));
            assert_eq!(get(&rows, &format!("i{e}"), "fill").map(str::to_string), want, "種 {seed} 要素 {e}\n{svg}\n{css}");
        }
    }
}
