//! `var()` の端の形の試験：1 か所の壊し込みで結果が変わる形（M7 の `var()` の実装の 3 回目のレビュー）。答えは Chrome 159 と同じ。

use super::{budget, fill, of, same, text, with};
use crate::cancel::{Cancel, Never};
use crate::doc::parse;
use crate::report::WarningKind;
use crate::style::ParseOptions;
use crate::xml::NONE;
use crate::xml::lex::{CALL_VAR, value_calls};
use std::sync::atomic::{AtomicU32, Ordering};

/// 壊れた値の警告の数と、はじめのものの位置の後ろの字。
fn bad(body: &str) -> (usize, String) {
    with(body, |d| {
        let list = d.styles.warnings.as_slice();
        let mut at = list.iter().filter(|w| w.kind == WarningKind::InvalidValue).map(|w| w.pos as usize);
        let first = at.next();
        let after = first.map(|p| String::from_utf8_lossy(&d.input[p..][..12]).into_owned());
        (usize::from(first.is_some()) + at.count(), after.unwrap_or_default())
    })
}

/// 3 つの名前の輪は、途中の代わりの値で切れない（3 つとも壊れた値）。
#[test]
fn cycles_of_three_names() {
    assert_eq!(fill("--x:var(--y,red);--y:var(--v);--v:var(--x);fill:var(--x,lime)"), "lime");
    assert_eq!(fill("--x:var(--y);--y:var(--v,red);--v:var(--x);fill:var(--v,lime)"), "lime");
    // 輪に入る手前の名前は、輪の値がないだけ
    assert_eq!(fill("--x:var(--y,red);--y:var(--v);--v:var(--y);fill:var(--x,lime)"), "red");
}

/// 展開した値の `revert-layer` は、戻った先の層の `revert-layer` もたどる。戻る前の規則の「分からない」も残る。
#[test]
fn revert_layer_twice() {
    let css = "@layer a{rect{fill:lime}}@layer b{rect{fill:red}.k{fill:var(--n,revert-layer)}}\
               @layer c{rect{fill:var(--n,revert-layer)}}";
    assert_eq!(of(&format!("<style>{css}</style><rect id='a' class='k'/>"), "a", "fill"), "lime");
    assert_eq!(of(&format!("<style>{css}</style><rect id='a'/>"), "a", "fill"), "red");
    let unsure = |rule: &str| {
        let css = format!("@layer a{{rect{{--c:lime}}}}{rule}{{rect{{--c:revert-layer}}}}rect{{fill:var(--c)}}");
        with(&format!("<style>{css}</style><rect/>"), |d| d.styles.unsure != NONE)
    };
    assert!(unsure("@supports (fill:foo(1))"));
    assert!(!unsure("@supports (fill:red)"));
}

/// 印は、塊をまたぐ長い値と、escape の後ろの改行（2 字）を越えて付く。
#[test]
fn marks_in_long_values() {
    let b = budget();
    for pad in [0, 65_530, 65_533, 65_535, 65_536, 300_000] {
        let v = format!("{}var(--n,lime)", " ".repeat(pad));
        assert_eq!(value_calls(v.as_bytes(), &b).unwrap(), CALL_VAR, "{pad}");
        let v = format!("{}covar(--n,lime)", " ".repeat(pad));
        assert_eq!(value_calls(v.as_bytes(), &b).unwrap(), 0, "{pad}");
    }
    for v in ["\\76\r\nar(--n)", "\\76\nar(--n)", "v\\61\r\nr(--n)", "\\76 \\61 \\72\r\n(--n)"] {
        assert_eq!(value_calls(v.as_bytes(), &b).unwrap(), CALL_VAR, "{v:?}");
    }
    assert_eq!(value_calls(b"\\76\r\n\nar(--n)", &b).unwrap(), 0);
    // 長い値の途中でも中止の印を見る（3 つ目の塊の頭で止まる）
    struct After(AtomicU32);
    impl Cancel for After {
        fn cancelled(&self) -> bool {
            self.0.fetch_sub(1, Ordering::Relaxed) == 0
        }
    }
    let after = After(AtomicU32::new(2));
    let b = crate::budget::Budget::new(crate::error::Stage::Parse, u64::MAX, u64::MAX, &after);
    assert_eq!(value_calls(" ".repeat(130_000).as_bytes(), &b), Ok(0));
    assert_eq!(value_calls(" ".repeat(1 << 18).as_bytes(), &b), Err(crate::error::Error::Cancelled));
    assert_eq!(of("<path id='a' fill='\\76&#13;&#10;ar(--n,lime)'/>", "a", "fill"), "lime");
}

/// escape の後ろの改行（CR と LF の 2 字）は、空白 1 つと同じに、値の終わりから落とす。
#[test]
fn escapes_before_a_line_break() {
    for end in ["&#13;&#10;", "&#10;", "&#13;", " "] {
        for v in [format!("--a:gre\\65{end};fill:var(--a)"), format!("fill:var(--z,gre\\65{end})")] {
            assert_eq!(fill(&format!("{v} n")), "gre\\65 n", "{v}");
        }
    }
}

/// 値の終わりの `!important` は 1 つだけ。
#[test]
fn doubled_important_is_malformed() {
    let a = |v: &str| of(&format!("<path id='a' fill='var(--n,lime){v}'/>"), "a", "fill");
    assert_eq!(a(" !important"), "lime");
    assert_eq!(a(" !important important"), "-");
    assert_eq!(a(" !important !important"), "-");
    assert_eq!(a(" important"), "<unset>");
}

/// 幾何のプレゼンテーション属性だけは、`!important` を受けない（壊れた値：規則が効く）。
#[test]
fn geometry_attributes_do_not_take_important() {
    let get = |tag: &str, name: &str, css: &str| {
        let body = format!("<style>.c{{{css}}}</style><{tag} id='a' class='c' {name}='var(--n,7px) !important'/>");
        of(&body, "a", name)
    };
    for (tag, names) in [
        ("rect", &["x", "y", "width", "height", "rx", "ry"][..]),
        ("circle", &["cx", "cy", "r"]),
        ("ellipse", &["cx", "cy", "rx", "ry"]),
        ("image", &["x", "y", "width", "height"]),
        ("use", &["x", "y"]),
        ("svg", &["x", "y"]),
        ("symbol", &["x", "y"]),
    ] {
        for name in names {
            assert_eq!(get(tag, name, ""), "-", "{tag} {name}");
            assert_eq!(get(tag, name, &format!("{name}:3px")), "3px", "{tag} {name}");
        }
    }
    for name in ["width", "height"] {
        let get = |css: &str| {
            let svg = format!(
                "<svg xmlns='http://www.w3.org/2000/svg' {name}='var(--n,7px) !important'><style>{css}</style></svg>"
            );
            let d = parse(svg.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
            text(&d, d.styles.of(0), name)
        };
        assert_eq!((get(""), get(&format!("svg{{{name}:3px}}"))), ("-".into(), "3px".into()), "{name}");
    }
    for name in ["stroke-width", "stroke-dashoffset"] {
        assert_eq!(get("rect", name, &format!("{name}:3px")), "7px", "{name}");
    }
    assert_eq!(bad("<rect width='var(--n,7px) !important'/>"), (1, "width='var(-".into()));
}

/// `@property` の名前は 1 つだけ（空白で 2 つ書けば、どちらも登録しない）。
#[test]
fn property_takes_one_name() {
    let refused = |head: &str, name: &str| {
        let css = format!("@property {head}{{syntax:\"*\";inherits:false;initial-value:lime}}");
        with(&format!("<style>{css}</style><rect fill='var({name},red)'/>"), |d| d.styles.registered)
    };
    assert!(refused("--q", "--q"));
    for name in ["--q", "--r"] {
        assert!(!refused("--q --r", name), "{name}");
    }
}

/// `var()` のない文書でも、文書の表と影の木の表の行はプロパティの番号の順（`with` が照らす）。
#[test]
fn rows_stay_in_order_without_references() {
    let css = "g{stroke:red;fill:lime;opacity:.5}.a{x:1px;clip-rule:evenodd;fill:red!important;all:unset}\
               #a{y:2px;color:red}";
    let own =
        "stroke='blue' y='3' fill='navy' transform='scale(2)' style='width:4px;fill:tan;stroke-width:2;--b:1;cx:3px'";
    let body = format!("<g id='p' class='a' {own}><rect id='a' class='a' {own}/><svg id='s' {own}/></g>");
    for uses in ["", "<use href='#p' fill='red'/>", "<use href='#p'/><use href='#a' style='y:5px'/>"] {
        for flip in [false, true] {
            let body = if flip { format!("{uses}{body}") } else { format!("{body}{uses}") };
            assert_eq!(of(&format!("<style>{css}</style>{body}"), "a", "y"), "2px", "{uses}");
            // 結合子のある規則があれば、`use` の中身を影の木として照らし直す
            with(&format!("<style>{css}g > #a{{ry:3px;cy:1px;fill:tan}}</style>{body}"), |d| {
                assert_eq!(d.styles.shadow.is_empty(), uses.is_empty(), "{uses}");
                assert_eq!(text(d, d.styles.of(super::node(d, "a")), "ry"), "3px");
            });
        }
    }
}

/// つなぎ目の注釈は、字の幅に依らず値の長さに数えない。
#[test]
fn joints_do_not_count_with_wide_letters() {
    for c in ["あ", "é", "\u{1F600}"] {
        let half = c.repeat(if c.len() == 4 { 1 << 19 } else { 1 << 20 });
        let get = |more: &str| {
            let css = format!("--a:{half};--b:var(--a)var(--a){more};--c:var(--b);fill:var(--c,lime)");
            of(&format!("<path id='a' style='{css}'/>"), "a", "fill")
        };
        assert_eq!(get(""), "<unset>", "{c}");
        assert_eq!(get("y"), "lime", "{c}");
    }
}

/// 長すぎて壊れた値になったカスタムプロパティも、1 度だけ警告する。
#[test]
fn too_long_custom_properties_warn() {
    let css = |n: usize| {
        let mut css = String::from("--a0:0123456789abcdef;");
        for k in 1..=n {
            css += &format!("--a{k}:var(--a{0})var(--a{0});", k - 1);
        }
        format!("<path id='a' style='{css}fill:var(--a{n},lime)'/>")
    };
    // 16 字の倍々：17 段で 2²¹ 字（ちょうど上限。色でないので fill が壊れる）、18 段目が長すぎる
    for (n, used) in [(17, "<unset>"), (18, "lime")] {
        let (body, count) = (css(n), bad(&css(n)).0);
        assert_eq!((of(&body, "a", "fill").as_str(), count), (used, 1), "{n}");
    }
}

/// 描かない所の長すぎる値は、関係のない `use` の写しがあっても警告しない。
#[test]
fn too_long_custom_properties_in_defs() {
    let mut css = String::from("--a0:0123456789abcdef;");
    for k in 1..=18 {
        css += &format!("--a{k}:var(--a{0})var(--a{0});", k - 1);
    }
    let long = format!("<defs><g style='{css}'><path id='a' fill='var(--a18,lime)'/></g></defs>");
    let uses =
        "<defs><path id='p' fill='var(--c)'/></defs><use href='#p' style='--c:red'/><use href='#p' style='--c:lime'/>";
    assert_eq!(bad(&long).0, 0);
    assert_eq!(bad(&format!("{long}{uses}")).0, 0);
    assert_eq!(bad(&format!("{long}{uses}<use href='#a'/>")).0, 0);
    assert_eq!(bad(&format!("{uses}{}", long.replace("defs", "g"))).0, 1);
}

/// 描かない所の警告は、写した要素の分だけを出す。
#[test]
fn warnings_of_the_copied_element_only() {
    let defs =
        "<defs><rect id='p' fill='var(--p)'/><rect id='q' stroke='var(--q)'/><rect id='r' color='var(--r)'/></defs>";
    assert_eq!(bad(defs).0, 0);
    for (id, name) in [("p", "fill='var(--"), ("q", "stroke='var("), ("r", "color='var(-")] {
        let (n, at) = bad(&format!("{defs}<use href='#{id}'/>"));
        assert_eq!((n, at.as_str()), (1, name), "{id}");
    }
}

/// `feImage` の参照先は、書いた順に依らずどれも「描く所」になる。
#[test]
fn image_targets_in_any_order() {
    let parts: String =
        (0..6).map(|k| format!("<g id='g{k}'><rect fill='var(--n)' stroke='var(--z{k})'/></g>")).collect();
    let images: String = [5, 2, 4, 0, 3, 1].iter().map(|k| format!("<feImage href='#g{k}'/>")).collect();
    let body = format!("<defs>{parts}</defs><filter id='f'>{images}</filter><rect filter='url(#f)'/>");
    assert_eq!(bad(&body).0, 12);
    assert_eq!(bad(&format!("<defs>{parts}</defs>")).0, 0);
}

/// 長さの属性は、名前空間のないものだけを展開する。全体の言葉は長さでない（0）。
#[test]
fn length_attributes_edges() {
    let line =
        |at: &str| format!("<g xmlns:f='urn:f'><line x2='30' y1='20' y2='20' stroke='red' stroke-width='6' {at}/></g>");
    same(&line("f:x1='var(--n,9)'"), &line(""));
    same(&line("f:x1='var(--n,9)' x1='var(--n,5)'"), &line("x1='5'"));
    let grad = |v: &str| {
        format!(
            "<linearGradient id='g' x2='{v}'><stop stop-color='red'/><stop offset='1' stop-color='blue'/>\
             </linearGradient><rect width='100' height='100' fill='url(#g)'/>"
        )
    };
    for w in ["inherit", "initial", "unset", "revert", "revert-layer"] {
        same(&grad(&format!("var(--n,{w})")), &grad("0"));
    }
}

/// 大きさの決まらない文書では、`vw` に展開された値も、直に書いた `vw` と同じく次に弱い宣言へ落とす。
#[test]
fn viewport_units_without_a_size() {
    let got = |size: &str, style: &str| {
        let src = format!("<svg xmlns='http://www.w3.org/2000/svg' {size}><rect id='r' style='{style}'/></svg>");
        let d = parse(src.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
        text(&d, d.styles.of(1), "stroke-width")
    };
    for v in ["5vw", "var(--w)", "var(--z,5vw)"] {
        let style = format!("--w:5vw;stroke-width:3;stroke-width:{v}");
        assert_eq!((got("", &style), got("width='9' height='9'", &style)), ("3".into(), "5vw".into()), "{v}");
    }
}

/// 根の大きさに使えた値は、CSS の値としては壊れていても（単位のない数）警告しない。使えない値は警告する。
#[test]
fn root_sides_warn_only_when_unused() {
    let count = |at: &str| {
        let src = format!("<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 10 20' {at}/>");
        let d = crate::doc::parse(src.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
        d.styles.warnings.as_slice().iter().filter(|w| w.kind == WarningKind::InvalidValue).count()
    };
    for v in ["200", "1e2", "50%", "2em", "0.5"] {
        assert_eq!(count(&format!("width='var(--n,{v})' height='var(--n,{v})'")), 0, "{v}");
    }
    for v in ["red", "-5", "-5px", "200 3", "200 foo", "", "()"] {
        assert_eq!(count(&format!("width='var(--n,{v})' height='var(--n,{v})'")), 2, "{v}");
    }
    assert_eq!(count("width='var(--n,200)' height='var(--n)'"), 1);
    // 入れ子の svg と rect では、そのまま壊れた値
    assert_eq!(bad("<rect width='var(--n,200)'/>").0, 1);
}
