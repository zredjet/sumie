#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use super::*;
use crate::cancel::Never;
use crate::css::select::{S_TYPE, Simple};
use crate::error::Stage;

/// 持ち続ける量の式（`Sheet::bytes` と同じ。まとめた層の表は層の節の数の容量で取る）。
fn counts_bytes(c: &SheetCounts) -> u64 {
    let m = |n: u64, size: usize| n.saturating_mul(size as u64);
    [
        c.text,
        c.names,
        m(c.rules, size_of::<Rule>()),
        m(c.decls, size_of::<Decl>()),
        m(c.selectors, size_of::<crate::css::select::Selector>()),
        m(c.compounds, size_of::<crate::css::select::Compound>()),
        m(c.simples, size_of::<crate::css::select::Simple>()),
        m(c.conds, size_of::<Cond>()),
        m(c.layers, size_of::<Layer>()),
        m(c.layers, size_of::<u32>()),
        m(c.ns, size_of::<NsDecl>()),
        c.ns_names,
        m(c.notes, size_of::<Note>()),
        m(c.registered, size_of::<Registered>()),
        m(c.regions, size_of::<Region>()),
    ]
    .iter()
    .sum()
}

fn sheet(sheets: &[(&str, Option<&str>)]) -> Sheet {
    let budget = Budget::new(Stage::Parse, u64::MAX, u64::MAX, &Never);
    // 数える段と同じに伸ばしながら読み、測った量で読み直して同じになることも確かめる
    let mut a = SheetBuilder::new(&budget);
    for (k, (css, media)) in sheets.iter().enumerate() {
        a.add(css.as_bytes(), media.map(str::as_bytes), (k as u32 * 100, 0)).unwrap();
    }
    let counts = a.counts();
    let budget2 = Box::leak(Box::new(Budget::new(Stage::Parse, u64::MAX, u64::MAX, &Never)));
    let mut b = SheetBuilder::with_counts(budget2, &counts).unwrap();
    for (k, (css, media)) in sheets.iter().enumerate() {
        b.add(css.as_bytes(), media.map(str::as_bytes), (k as u32 * 100, 0)).unwrap();
    }
    assert_eq!(b.counts(), counts);
    let sh = b.finish().unwrap();
    assert_eq!(sh.bytes(), counts_bytes(&counts));
    assert!(budget2.max_spend() < crate::budget::CANCEL_INTERVAL);
    sh
}

/// 規則ごとの（最初の選択子の右端の型の名前、宣言の名前と値、条件の字句、層の順位）。
type Row = (String, Vec<(String, String, bool)>, Vec<String>, u32);

fn rules(sh: &Sheet) -> Vec<Row> {
    let text = sh.text.as_slice();
    let names = sh.names.as_slice();
    // 条件はどれも真として層の順位を決める
    let budget = Box::leak(Box::new(Budget::new(Stage::Parse, u64::MAX, u64::MAX, &Never)));
    let all = vec![1u8; sh.conds.len()];
    let ranks = sh.layer_ranks(&all, budget).unwrap();
    let rank = |r: &Rule| {
        if r.layer == NONE { u32::MAX } else { ranks.as_slice()[sh.layers.as_slice()[r.layer as usize].canon as usize] }
    };
    sh.rules
        .as_slice()
        .iter()
        .map(|r| {
            let sel = sh.selectors.as_slice()[r.selector as usize];
            let comp = sh.compounds.as_slice()[sel.subject as usize];
            let first: Simple = sh.simples.as_slice()[comp.first as usize];
            let ty =
                if first.kind == S_TYPE { String::from_utf8_lossy(first.a.of(names)).to_string() } else { "?".into() };
            let decls = sh.decls.as_slice()[r.decls.start as usize..r.decls.end as usize]
                .iter()
                .map(|d| {
                    (
                        String::from_utf8_lossy(d.name.of(text)).to_string(),
                        String::from_utf8_lossy(d.value.of(text)).to_string(),
                        d.important != 0,
                    )
                })
                .collect();
            let mut conds = Vec::new();
            let mut c = r.cond;
            while c != NONE {
                let cond = sh.conds.as_slice()[c as usize];
                conds.push(String::from_utf8_lossy(cond.text.of(text)).to_string());
                c = cond.parent;
            }
            (ty, decls, conds, rank(r))
        })
        .collect()
}

#[test]
fn rules_and_declarations() {
    let sh = sheet(&[("rect { fill: red; stroke: blue !important } /* c */ g{opacity:.5}", None)]);
    let r = rules(&sh);
    assert_eq!(r.len(), 2);
    assert_eq!(r[0].0, "rect");
    assert_eq!(r[0].1, [("fill".into(), "red".into(), false), ("stroke".into(), "blue".into(), true)]);
    assert_eq!(r[1].0, "g");
    assert_eq!(sh.rules.as_slice().iter().map(|r| r.order).collect::<Vec<_>>(), [0, 1]);
    assert_eq!(r[0].3, u32::MAX);
}

/// 範囲の表：（外の範囲、根の選択子の規則、限りの規則、中の規則の範囲）と、警告の数。
fn regions(css: &str) -> (Vec<(u32, u32, u32, u32, u32)>, usize) {
    let sh = sheet(&[(css, None)]);
    let all = sh.rules.len() as u32;
    for r in sh.regions.as_slice() {
        assert!(r.rules.start <= r.rules.end && r.rules.end <= all, "{css}");
        assert!(r.compounds.start <= r.compounds.end && r.compounds.end as usize <= sh.compounds.len(), "{css}");
        // 中の規則の右端の複合は、範囲の複合の中にある
        for x in &sh.rules.as_slice()[r.rules.start as usize..r.rules.end as usize] {
            let subject = sh.selectors.as_slice().get(x.selector as usize).map(|s| s.subject);
            assert!(subject.is_none_or(|s| (r.compounds.start..r.compounds.end).contains(&s)), "{css}");
        }
    }
    let rows = sh.regions.as_slice().iter().map(|r| (r.parent, r.start, r.limit, r.rules.start, r.rules.end)).collect();
    (rows, sh.notes.len())
}

/// 範囲は、規則の番号の範囲で中の規則を持つ。閉じ方・入れ子・裸の宣言・壊れた前置きのどれでも、範囲の終わりを書く。
#[test]
fn scopes_hold_their_rules() {
    let n = NONE;
    let cases: &[(&str, &[(u32, u32, u32, u32, u32)], usize)] = &[
        ("@scope (g) { a {} b {} } c {}", &[(n, 0, n, 1, 3)], 0),
        ("@scope (g) to (h) { a {} } c {}", &[(n, 0, 1, 1, 3)], 0),
        ("@scope { a {} }", &[(n, n, n, 0, 1)], 0),
        ("@scope to (h) { }", &[(n, n, 0, 0, 1)], 0),
        ("@scope (g) { @scope (h) { a {} } b {} }", &[(n, 0, n, 1, 4), (0, 1, n, 2, 3)], 0),
        ("@scope (g) { @media all { a {} @layer x { b {} } } } c {}", &[(n, 0, n, 1, 3)], 0),
        // 裸の宣言は、続くものごとに 1 つの規則
        ("@scope (g) { x:1; y:2; a {} z:3 } c {}", &[(n, 0, n, 1, 4)], 0),
        ("@scope (g) { x:1", &[(n, 0, n, 1, 2)], 0),
        ("@scope (g) { a {", &[(n, 0, n, 1, 2)], 0),
        ("@scope (g) { @media all { a {}", &[(n, 0, n, 1, 2)], 0),
        // 当てない選択子：根では残りだけ、限りでは範囲ごと（根の選択子を空にする）
        ("@scope (g, :has(a)) { a {} }", &[(n, 0, n, 1, 2)], 1),
        ("@scope to (:has(a)) { a {} }", &[(n, 0, 1, 1, 3)], 1),
        // 壊れた前置きは塊ごと飛ばす
        ("@scope (!) { a {} } b {}", &[], 1),
        ("@scope (g) to { a {} } b {}", &[], 1),
        ("@scope (g)(h) { a {} } b {}", &[], 1),
        ("@scope (g);", &[], 1),
    ];
    for (css, want, notes) in cases {
        assert_eq!(regions(css), (want.to_vec(), *notes), "{css}");
    }
}

#[test]
fn recovery() {
    // 壊れたセレクタの規則は塊ごと捨て、次の規則は当てる・`<!--`・`-->` は飛ばす・閉じない規則は終わりで閉じる
    let sh = sheet(&[("<!-- g {fill:green} --> circle:bogus {x:y} path { fill: blue", None)]);
    let r = rules(&sh);
    assert_eq!(r.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["g", "path"]);
    assert_eq!(r[1].1, [("fill".into(), "blue".into(), false)]);
    let warnings: Vec<WarningKind> = sh.notes.as_slice().iter().map(|n| n.kind).collect();
    assert_eq!(warnings, [WarningKind::InvalidSelector]);
    // 前置きの `[` は `]` まで読む（CSS Syntax の simple block）。閉じなければ終わりまで前置きになり、規則は捨てる（Chrome と同じ）
    let sh = sheet(&[("rect[ {fill:red} g {fill:green}", None)]);
    assert_eq!(rules(&sh).len(), 0);
    let sh = sheet(&[("rect[ {fill:red}] {fill: red} g {fill:green}", None)]);
    assert_eq!(rules(&sh).iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["g"]);
    // 前置きのかっこの中の `{` は塊でない（閉じないので規則は捨てる）
    let sh = sheet(&[("rect:is(.a {fill:red} g {fill: green}", None)]);
    assert_eq!(rules(&sh).len(), 0);
}

#[test]
fn conditions_and_media_attribute() {
    let sh = sheet(&[
        (
            "@media screen and (min-width: 10px) { @supports (fill: red) { rect { fill: red } } g { x: y } } circle {}",
            Some("print"),
        ),
        ("@media print { path {} }", None),
    ]);
    let r = rules(&sh);
    assert_eq!(r[0].0, "rect");
    assert_eq!(r[0].2, ["(fill: red)", "screen and (min-width: 10px)", "print"]);
    assert_eq!(r[1].2, ["screen and (min-width: 10px)", "print"]);
    assert_eq!(r[2].2, ["print"]);
    assert_eq!(r[3].2, ["print"]);
    assert_eq!(
        sh.conds.as_slice().iter().map(|c| c.kind).collect::<Vec<_>>(),
        [COND_MEDIA, COND_MEDIA, COND_SUPPORTS, COND_MEDIA]
    );
}

#[test]
fn layers_rank() {
    // 順位：a.y < a.x（名前の初めての順） < a（層そのもの） < b < 名前のない層 < 層のない規則
    let sh = sheet(&[(
        "@layer a, b; @layer b { rect {} } @layer a { @layer y { g {} } circle {} } @layer a.x { path {} } @layer { line {} } text {}",
        None,
    )]);
    let r = rules(&sh);
    let rank = |ty: &str| r.iter().find(|x| x.0 == ty).unwrap().3;
    assert!(rank("g") < rank("path"));
    assert!(rank("path") < rank("circle"));
    assert!(rank("circle") < rank("rect"));
    assert!(rank("rect") < rank("line"));
    assert_eq!(rank("text"), u32::MAX);
    // 壊れた @layer は塊ごと飛ばす
    let sh = sheet(&[("@layer a b { rect {} } @layer a, { g {} } circle {}", None)]);
    assert_eq!(rules(&sh).iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["circle"]);
}

#[test]
fn namespaces_and_other_at_rules() {
    let sh = sheet(&[
        (
            "@charset \"utf-8\"; @import url(a.css); @namespace svg url(http://www.w3.org/2000/svg); svg|rect {} @namespace x \"urn:x\"; x|g {} @font-face { src: url(data:font/woff2;base64,AAAA), url( DATA:x), url(f.woff), url(\"g.ttf\"), url(\"\") } @keyframes k { from {} } line {}",
            None,
        ),
        // `@namespace` は `<style>` ごと
        ("svg|path {} circle {}", None),
    ]);
    let r = rules(&sh);
    // 規則のあとの @namespace は効かないので x|g は壊れたセレクタ
    assert_eq!(r.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["rect", "line", "circle"]);
    let text = sh.names.as_slice();
    let unread: Vec<String> = sh
        .notes
        .as_slice()
        .iter()
        .filter(|n| n.unread != 0)
        .map(|n| String::from_utf8_lossy(n.href.of(text)).to_string())
        .collect();
    // 空と `data:` は外を指さないので載せない（中身を写さない。CSS の 3 回目のレビュー）
    assert_eq!(unread, ["a.css", "f.woff", "g.ttf"]);
    assert!(
        sh.notes
            .as_slice()
            .iter()
            .filter(|n| n.unread == 0)
            .all(|n| matches!(n.kind, WarningKind::AtRule | WarningKind::InvalidSelector))
    );
}

/// どの 3 バイトの並びでも止まり、落ちない。
#[test]
fn all_three_byte_sequences() {
    let alphabet = b"{}()[];:@,a ";
    for &x in alphabet {
        for &y in alphabet {
            for &z in alphabet {
                let css = [x, y, z, b'{', x, y, z];
                let budget = Budget::new(Stage::Parse, u64::MAX, u64::MAX, &Never);
                let mut a = SheetBuilder::new(&budget);
                a.add(&css, None, (0, 0)).unwrap();
                a.finish().unwrap();
            }
        }
    }
}

/// 層の順は真の条件の所で名前を書いた順（偽の `@media` の中で初めて書いた名前は順に入らない。Chrome と同じ）。
#[test]
fn layer_order_follows_true_conditions() {
    let sh = sheet(&[("@media print { @layer b; } @layer a { rect {} } @layer b { g {} }", None)]);
    let budget = Box::leak(Box::new(Budget::new(Stage::Parse, u64::MAX, u64::MAX, &Never)));
    let rank_of = |cond_ok: &[u8], ty: &str| {
        let ranks = sh.layer_ranks(cond_ok, budget).unwrap();
        let r = rules(&sh).iter().position(|x| x.0 == ty).unwrap();
        let rule = sh.rules.as_slice()[r];
        ranks.as_slice()[sh.layers.as_slice()[rule.layer as usize].canon as usize]
    };
    // print が偽：a、b の順
    assert!(rank_of(&[0], "rect") < rank_of(&[0], "g"));
    // print が真：b、a の順
    assert!(rank_of(&[1], "g") < rank_of(&[1], "rect"));
}

/// 層の名前：escape を解いて比べる。空の項目・`.` の前後の空白・全体の言葉は壊れている。
#[test]
fn layer_names() {
    // `\62` は b と同じ層
    let sh = sheet(&[("@layer \\62, a; @layer a { rect {} } @layer b { g {} }", None)]);
    let r = rules(&sh);
    let rank = |ty: &str| r.iter().find(|x| x.0 == ty).unwrap().3;
    assert!(rank("g") < rank("rect"));
    for bad in
        ["@layer b,,a;", "@layer a,;", "@layer ,a;", "@layer a .b;", "@layer a.;", "@layer initial;", "@layer a b;"]
    {
        let sh = sheet(&[(bad, None)]);
        assert_eq!(sh.layers.len(), 0, "{bad}");
        assert!(sh.notes.as_slice().iter().any(|n| n.kind == WarningKind::AtRule), "{bad}");
    }
    // 多くの層も、層の数 × log の手間で決める
    let many: String = format!("@layer {};", (0..30000).map(|i| format!("a{i}")).collect::<Vec<_>>().join(","));
    let budget = Budget::new(Stage::Parse, u64::MAX, u64::MAX, &Never);
    let mut b = SheetBuilder::new(&budget);
    b.add(many.as_bytes(), None, (0, 0)).unwrap();
    let sh = b.finish().unwrap();
    let all: Vec<u8> = Vec::new();
    sh.layer_ranks(&all, &budget).unwrap();
    assert!(budget.work() < 40_000_000, "{}", budget.work());
    assert!(budget.max_spend() < crate::budget::CANCEL_INTERVAL);
}

/// `@namespace`・`@import` を書ける所（壊れた規則と知らないアットルールは数えない。Chrome と同じ）。
#[test]
fn namespace_and_import_order() {
    const NS: &str = "@namespace s url(http://www.w3.org/2000/svg); s|rect {}";
    for (head, kept) in [
        ("x!{} ", true),
        ("@foo; ", true),
        ("@layer a; ", true),
        ("@import url(x.css); ", true),
        ("@charset \"x\"; ", true),
        ("@media all {} ", false),
        ("@layer a {} ", false),
        ("@font-face {} ", false),
        ("g {} ", false),
    ] {
        let sh = sheet(&[(&format!("{head}{NS}"), None)]);
        let n = rules(&sh).iter().filter(|x| x.0 == "rect").count();
        assert_eq!(n == 1, kept, "{head}");
    }
    // 正しい規則と @namespace のあとの @import は読まない
    let sh =
        sheet(&[("@import url(a.css); @namespace url(urn:x); @import url(b.css); rect {} @import url(c.css);", None)]);
    let names = sh.names.as_slice();
    let unread: Vec<String> = sh
        .notes
        .as_slice()
        .iter()
        .filter(|n| n.unread != 0)
        .map(|n| String::from_utf8_lossy(n.href.of(names)).to_string())
        .collect();
    assert_eq!(unread, ["a.css"]);
}

/// 当てないセレクタと入れ子の規則は警告する。
#[test]
fn unsupported_and_nested_warnings() {
    let sh = sheet(&[("rect:has(a), g {} circle { x { } fill: red }", None)]);
    let kinds: Vec<WarningKind> = sh.notes.as_slice().iter().map(|n| n.kind).collect();
    assert_eq!(kinds, [WarningKind::UnsupportedSelector, WarningKind::NestedRule]);
    // 当てる選択子のない規則も宣言は読む
    let sh = sheet(&[("rect:has(a) { fill: red } g { fill: blue }", None)]);
    assert_eq!(sh.rules.as_slice()[0].selector, NONE);
    assert_eq!(sh.rules.len(), 2);
}

/// `@layer default` は名前として受ける。`;` のないまま閉じた `@layer a` と `@import … layer(a)` も層の順に入る（Chrome と
/// 同じ）。多くの `@namespace` は書いた順に足し、引く前に 1 度だけ並べる。
#[test]
fn layer_statements_and_many_namespaces() {
    let order = |css: &str| {
        let sh = sheet(&[(css, None)]);
        let r = rules(&sh);
        let rank = |ty: &str| r.iter().find(|x| x.0 == ty).unwrap().3;
        rank("g") < rank("rect")
    };
    assert!(order("@layer default { g {} } @layer x { rect {} }"));
    assert!(order("@media all { @layer a } @layer b { rect {} } @layer a { g {} }"));
    assert!(order("@import url(x.css) layer(a); @layer b { rect {} } @layer a { g {} }"));
    let many: String =
        (0..20_000).map(|i| format!("@namespace p{i} url(urn:{i});")).collect::<String>() + "p19999|rect {}";
    let budget = Budget::new(Stage::Parse, u64::MAX, u64::MAX, &Never);
    let mut b = SheetBuilder::new(&budget);
    b.add(many.as_bytes(), None, (0, 0)).unwrap();
    let sh = b.finish().unwrap();
    assert_eq!(sh.rules.len(), 1);
    assert!(budget.work() < 100_000_000, "{}", budget.work());
}

/// 同じ接頭辞の `@namespace` を何度も書いても、読む段の容量（数える段の山）で伸び直さない（CSS の 3 回目のレビュー）。
#[test]
fn namespace_counts_cover_the_peak() {
    let css: String = (0..50).map(|i| format!("@namespace p url(urn:{i}); ")).collect();
    let b = Budget::new(crate::error::Stage::Parse, u64::MAX, u64::MAX, &crate::cancel::Never);
    let mut sb = SheetBuilder::new(&b);
    sb.add(css.as_bytes(), None, (0, 0)).unwrap();
    let c = sb.counts();
    assert!(c.ns >= 50, "{}", c.ns);
    let mut sb = SheetBuilder::with_counts(&b, &c).unwrap();
    sb.add(css.as_bytes(), None, (0, 0)).unwrap();
    let sh = sb.finish().unwrap();
    assert_eq!(sh.ns.len(), 1);
}

/// `@namespace` と、窓を閉じないもの（壊れた規則・形の壊れた `@supports`）を交互に書いても、並べ直すのは尾が 64 個を
/// 超えたときだけ（全体で O(n² / 64)。直す前は 5,000 個で 20 億単位。CSS の 4 回目のレビュー）。
#[test]
fn namespace_alternation_is_bounded() {
    let work = |n: usize, other: &str| {
        let css: String = (0..n).map(|i| format!("@namespace p{i} url(urn:{i});{other}")).collect();
        let b = Budget::new(crate::error::Stage::Parse, u64::MAX, u64::MAX, &crate::cancel::Never);
        let mut sb = SheetBuilder::new(&b);
        sb.add(css.as_bytes(), None, (0, 0)).unwrap();
        let _ = sb.finish().unwrap();
        b.work()
    };
    for other in ["!{}", "@supports (a) and (b) or (c){}"] {
        let w = work(5_000, other);
        assert!(w < 40_000_000, "{other}：{w}");
    }
}
