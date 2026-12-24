//! `var()` の場面ごとの試験：1 か所の壊し込みで変わる形（M7 の `var()` の実装の 1 回目のレビュー）。絵は、値を直に書いた形と比べる
//! （Chrome 159 でも同じ絵になる）。

use super::{same, with};
use crate::cancel::Never;
use crate::report::WarningKind;
use crate::style::ParseOptions;

/// 値を渡す部品（20×20 の四角。値がなければ灰色）。
const PART: &str = "<symbol id='s'><path d='M0 0H20V20H0Z' fill='var(--c,gray)'/></symbol>";

fn square(at: &str, fill: &str) -> String {
    format!("<path transform='translate({at})' d='M0 0H20V20H0Z' fill='{fill}'/>")
}

/// 展開した値の番号は、規則の値の番号の後ろに続く（規則の値と取り違えない）。置き場の違う同じ範囲も分ける。
#[test]
fn expanded_values_do_not_take_the_numbers_of_rules() {
    let clips = "<clipPath id='a'><path d='M0 0H10V10H0Z'/></clipPath><clipPath id='b'><path d='M0 0H15V15H0Z'/></clipPath>\
                 <mask id='m'><path d='M0 0H10V10H0Z' fill='#fff'/></mask><mask id='n'><path d='M0 0H15V15H0Z' \
                 fill='#fff'/></mask>";
    let paints = "<linearGradient id='g'><stop stop-color='red'/></linearGradient><pattern id='p' width='9' height='9' \
                  patternUnits='userSpaceOnUse'><path d='M0 0H4V9H0Z' fill='blue'/></pattern>";
    for (defs, prop, a, b) in [
        (clips, "clip-path", "url(#a)", "url(#b)"),
        (clips, "mask", "url(#m)", "url(#n)"),
        (paints, "fill", "url(#g)", "url(#p)"),
    ] {
        let two = |x: &str, y: &str| {
            format!("{defs}<path {x} d='M0 0H20V20H0Z'/><path {y} transform='translate(40)' d='M0 0H20V20H0Z'/>")
        };
        let plain = two(&format!("style='{prop}:{a}'"), &format!("style='{prop}:{b}'"));
        let rule = format!("<style>.q{{{prop}:{a}}}</style>");
        // 規則に直に書いた値と、style 属性・プレゼンテーション属性で展開した値
        same(&format!("{rule}{}", two("class='q'", &format!("style='--k:{b};{prop}:var(--k)'"))), &plain);
        same(&format!("{rule}{}", two("class='q'", &format!("style='--k:{b}' {prop}='var(--k)'"))), &plain);
        same(&format!("{rule}{}", two(&format!("style='--k:{b};{prop}:var(--k)'"), "class='q'")), &{
            two(&format!("style='{prop}:{b}'"), &format!("style='{prop}:{a}'"))
        });
    }
    // 規則の中の値（置き場は規則の字）と、つないだ値（置き場は展開した字）の範囲が同じ：`url(#p) red` はどちらも 6〜17 バイト目
    let of = |pad: &str| {
        format!(
            "<style>g{{--f:url(#p) red}}</style>{paints}<path style='--z:{pad};stroke-dasharray:var(--z) 1' d='M0 0H20V20H0Z'/>\
             <path transform='translate(30)' style='--u:url(#g);fill:var(--u) red' d='M0 0H20V20H0Z'/><g><path \
             transform='translate(60)' fill='var(--f)' d='M0 0H20V20H0Z'/></g>"
        )
    };
    let plain =
        format!("{paints}{}{}{}", square("0", "black"), square("30", "url(#g) red"), square("60", "url(#p) red"));
    for n in 1..24 {
        same(&of(&"1".repeat(n)), &plain);
    }
}

/// clipPath・mask・pattern・marker・feImage の参照先の中の `use` も、その場所の値で展開する。
#[test]
fn copies_inside_referenced_content() {
    let plain = |c: &str| format!("<path d='M0 0H20V20H0Z' fill='{c}'/>");
    for (var, want) in [
        (
            "<defs><mask id='k' style='--c:white'><use href='#s'/></mask></defs><rect width='90' height='90' fill='red' \
             mask='url(#k)'/>",
            format!("<mask id='k'>{}</mask><rect width='90' height='90' fill='red' mask='url(#k)'/>", plain("white")),
        ),
        (
            "<defs><pattern id='k' style='--c:lime' width='30' height='30' patternUnits='userSpaceOnUse'><use \
             href='#s'/></pattern></defs><rect width='90' height='90' fill='url(#k)'/>",
            format!(
                "<pattern id='k' width='30' height='30' patternUnits='userSpaceOnUse'>{}</pattern><rect width='90' \
                 height='90' fill='url(#k)'/>",
                plain("lime")
            ),
        ),
        (
            "<defs><marker id='k' style='--c:red' markerWidth='30' markerHeight='30' markerUnits='userSpaceOnUse'><use \
             href='#s'/></marker></defs><path d='M60 60H80' marker-start='url(#k)'/>",
            format!(
                "<marker id='k' markerWidth='30' markerHeight='30' markerUnits='userSpaceOnUse'>{}</marker><path d='M60 \
                 60H80' marker-start='url(#k)'/>",
                plain("red")
            ),
        ),
        (
            "<defs style='--c:red'><g id='t'><use href='#s'/></g></defs><filter id='f' x='0' y='0' width='1' \
             height='1'><feImage href='#t'/></filter><rect width='90' height='90' filter='url(#f)'/>",
            // `symbol` の 100% の大きさが feImage の写し方を変えるので、同じ部品を使う形と比べる
            format!(
                "<symbol id='r'>{}</symbol><defs><g id='t'><use href='#r'/></g></defs><filter id='f' x='0' y='0' \
                 width='1' height='1'><feImage href='#t'/></filter><rect width='90' height='90' filter='url(#f)'/>",
                plain("red")
            ),
        ),
    ] {
        same(&format!("{PART}{var}"), &want);
    }
}

/// 影の木の中でだけ当たる規則（`:first-child` は、影の木では `use` の先の根）の値も、`use` の場所の値で展開する。
#[test]
fn rules_that_match_only_in_copies() {
    let css = |v: &str| format!("<style>g:first-child path{{fill:{v}}}</style>");
    let part = "<g id='i'><path d='M0 0H20V20H0Z' fill='gray'/></g>";
    same(
        &format!(
            "{}<defs><g/>{part}</defs><use href='#i'/><use href='#i' x='50' style='--c:blue'/>",
            css("var(--c,lime)")
        ),
        &format!("{}{}", square("0", "lime"), square("50", "blue")),
    );
    // 値を渡すのは外の `use` で、中の `use` の規則は影の木の文脈のもの
    let outer = |c: &str| format!("<g id='o'><use href='#i'/><rect y='40' width='20' height='20' fill='{c}'/></g>");
    same(
        &format!(
            "{}<defs><g/>{part}{}</defs><use href='#o'/><use href='#o' x='50' style='--c:blue'/>",
            css("lime"),
            outer("var(--c)")
        ),
        &format!(
            "{}{}{}{}",
            square("0", "lime"),
            square("0 40", "black"),
            square("50", "lime"),
            square("50 40", "blue")
        ),
    );
}

/// 互いを指す `use` の輪：輪のために中身の欠けた写しを、輪でない道では使わない（絵は、値を分けない形と同じ所に描く）。
#[test]
fn copies_cut_by_a_cycle_are_not_reused() {
    // 自分を含む参照先を指す `use` を、よそから使う：輪を切るまでの 1 段は、使う場所の値になる
    let loops = |v: &str, c: &dyn Fn(&str) -> String| {
        let p = format!("<path d='M0 0H18V18H0Z' fill='{v}'/>");
        format!(
            "<g id='a'><use id='u' {} href='#a' y='40'/>{p}</g><use href='#u' x='40'/><g {}><use href='#u' x='60'/></g>\
             <defs><symbol id='s' overflow='visible'>{p}<use id='w' href='#s' x='3' y='20'/></symbol></defs><use {} \
             href='#w' x='20' y='20'/>",
            c("blue"),
            c("lime"),
            c("red")
        )
    };
    same(
        &loops("var(--c,black)", &|c| format!("style='--c:{c}'")),
        &loops("currentColor", &|c| format!("color='{c}'")),
    );
    let defs = |a: &str| {
        format!(
            "<defs><g id='a'><path d='M0 0H20V20H0Z' {a}/><use href='#b' x='30'/></g><g id='b'><path d='M0 0H20V20H0Z' \
             {a}/><use href='#a' y='30'/></g></defs>"
        )
    };
    let uses = |c: &str, x: u32| format!("<g {c}><use href='#a' x='{x}'/><use href='#b' x='{x}' y='50'/></g>");
    let var = defs("fill='var(--c,gray)'");
    let plain = defs("");
    same(&format!("{var}{}", uses("style='--c:red'", 0)), &format!("{plain}{}", uses("fill='red'", 0)));
    same(
        &format!("{var}{}{}", uses("style='--c:red'", 0), uses("style='--c:blue'", 60)),
        &format!("{plain}{}{}", uses("fill='red'", 0), uses("fill='blue'", 60)),
    );
}

/// 写しの中の `use` の `width`・`height` は、外の `use` の場所の値で展開する。実体の中の `var()` も読む。
#[test]
fn attributes_of_inner_uses_and_entities() {
    let part =
        "<symbol id='s' viewBox='0 0 10 10' preserveAspectRatio='none'><path d='M0 0H10V10H0Z' fill='red'/></symbol>";
    let inner = |w: &str| format!("{part}<defs><g id='o'><use href='#s' width='{w}' height='20'/></g></defs>");
    same(
        &format!("{}<use href='#o' style='--w:80'/><use href='#o' y='40' style='--w:40'/>", inner("var(--w,10)")),
        "<path d='M0 0H80V20H0Z' fill='red'/><path d='M0 40H40V60H0Z' fill='red'/>",
    );
    let doc = |dtd: &str, a: &str, b: &str| {
        let line = |x: &str, y: u32| format!("<line x2='{x}' y1='{y}' y2='{y}' stroke='red' stroke-width='9'/>");
        let src = format!(
            "{dtd}<svg xmlns='http://www.w3.org/2000/svg' width='100' height='100' style='--w:30px'>{}{}</svg>",
            line(a, 10),
            line(b, 30)
        );
        let d = crate::doc::parse(src.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
        super::drawn(&d, &src)
    };
    assert!(doc("<!DOCTYPE svg [<!ENTITY w \"var(--w)\">]>", "&w;", "&#118;ar(--w)") == doc("", "30", "30"));
}

/// カスタムプロパティの値と `var()` のある値の書き方・置き場ごとの決まり。
#[test]
fn values_by_place() {
    let p = |attrs: &str| format!("<path d='M0 0H20V20H0Z' {attrs}/>");
    // 塊と、ほかの字句が並ぶカスタムプロパティは正しい宣言（あとの宣言が勝ち、使うと壊れた値になる）
    same(&format!("<g style='--c:{{lime}} b;--c:red'>{}</g>", p("fill='var(--c,blue)'")), &p("fill='red'"));
    same(&format!("<g style='--c:red;--c:{{lime}} b'>{}</g>", p("style='fill:lime;fill:var(--c,blue)'")), &p(""));
    // 名前のない `var(` で終わる宣言は壊れている
    same(&p("style='fill:lime;fill:var('"), &p("fill='lime'"));
    // 単位のない幅は、規則では壊れた値、`style` 属性では長さ（同じ値を両方で使う）
    same(
        "<style>.a{width:var(--w)}</style><g style='--w:20'><rect y='50' class='a' height='20' fill='red'/><rect \
         style='width:var(--w)' height='20' fill='blue'/></g>",
        "<rect width='20' height='20' fill='blue'/>",
    );
    // `d` 属性（SVG の書き方）は `var()` を受けない。警告も出さず、展開もしない
    let d = "<g style='--d:M0 0H50V50H0Z'><path d='var(--d)' fill='red'/></g>";
    with(d, |d| {
        assert!(d.styles.expanded.as_slice().is_empty());
        assert!(!d.styles.warnings.as_slice().iter().any(|w| w.kind == WarningKind::InvalidValue));
    });
    // 縦書きの論理の大きさ
    same(
        "<g style='--w:80px'><rect style='writing-mode:vertical-rl;inline-size:20px;block-size:var(--w)' fill='red'/><rect \
         style='writing-mode:vertical-rl;inline-size:var(--w);block-size:10px' fill='blue'/></g>",
        "<rect width='80' height='20' fill='red'/><rect width='10' height='80' fill='blue'/>",
    );
}

/// 根の `background` の `var()`（sumie が別に覚える値）。
#[test]
fn root_background() {
    let of = |css: &str| {
        let src = format!("<svg xmlns='http://www.w3.org/2000/svg' width='100' height='100' style='{css}'/>");
        let d = crate::doc::parse(src.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
        super::drawn(&d, &src)
    };
    let lime = of("background:lime");
    assert!(lime.iter().any(|&x| x != 0));
    assert!(of("--c:lime;background:var(--c)") == lime);
    assert!(of("--c:lime;background-color:var(--c)") == lime);
}

/// 使うときに壊れた値の警告：sumie が読まない値に展開されて次の宣言に落ちるときも 1 つ。使わない部品の中では出さない。
#[test]
fn warnings_by_place() {
    let count = |body: &str| {
        with(body, |d| d.styles.warnings.as_slice().iter().filter(|w| w.kind == WarningKind::InvalidValue).count())
    };
    let mix = "--c:color-mix(in srgb,red,blue)";
    assert_eq!(count(&format!("<g style='{mix}'><path style='fill:lime;fill:var(--c)'/></g>")), 1);
    let part = |id: &str| format!("<symbol id='{id}'><path fill='var(--n)'/></symbol>");
    assert_eq!(count(&format!("{}{}<use href='#s'/>", part("never"), part("s"))), 1);
}

/// つなぎ目の注釈は値の長さに数えない（ちょうど上限の長さの値は使える）。
#[test]
fn joints_do_not_count_as_length() {
    let half = "x".repeat(1 << 20);
    let of = |more: &str| {
        let src = format!(
            "<svg xmlns='http://www.w3.org/2000/svg' width='100' height='100' style='--a:{half}'><path d='M0 0H20V20H0Z' \
             style='--b:var(--a)var(--a){more};--c:var(--b);fill:var(--c,lime)'/></svg>"
        );
        let d = crate::doc::parse(src.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
        super::drawn(&d, &src).get(..4).unwrap().to_vec()
    };
    // 使えれば「ある、色でない値」なので黒、長すぎれば --c が壊れた値なので代わりの値
    assert_eq!(of(""), [0, 0, 0, 255]);
    assert_eq!(of("y"), [0, 255, 0, 255]);
}

/// `@property` で登録した名前を使ったことは、つないだ値・輪の組・受け継いだ値・根の大きさ・分からない条件の規則を通っても残る。
#[test]
fn registered_names_flow_everywhere() {
    let at = |syntax: &str| format!("@property --x{{syntax:\"{syntax}\";inherits:true;initial-value:red}}");
    let refused = |css: &str, rest: &str| with(&format!("<style>{css}</style>{rest}"), |d| d.styles.registered);
    let p = |css: &str| format!("<path style='{css}'/>");
    assert!(refused(&at("*"), &p("--a:oklch(1 1 1) var(--x,1);fill:red;fill:var(--a)")));
    assert!(refused(&at("<color>").replace('<', "\\3c "), &p("fill:red")) == refused("", &p("fill:red")));
    assert!(refused(&at("*"), &p("--a:var(--b);--b:var(--a) var(--x);fill:var(--a,lime)")));
    assert!(refused(&at("*"), &format!("<g style='--a:var(--x)'>{}</g>", p("--a:inherit;fill:var(--a)"))));
    assert!(refused(&format!("@supports (fill:foo(1)){{{}}}", at("*")), "<path fill='var(--x,lime)'/>"));
    let src = format!(
        "<svg xmlns='http://www.w3.org/2000/svg' width='var(--x,50)' height='60'><style>@media \
         (max-width:10px){{{}}}</style><path d='M0 0H20V20H0Z'/></svg>",
        at("*")
    );
    assert!(crate::doc::parse(src.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap().styles.registered);
}

/// 見積もりの値の幅：長い代わりの値を持つ属性は、書いた長さではなく、展開した値を読む回数だけ見積もる（足りなければ項が
/// 抜け、多すぎれば重ねて数えている）。
#[test]
fn estimates_follow_the_expanded_values() {
    let est = |body: &str| {
        let src = format!("<svg xmlns='http://www.w3.org/2000/svg' width='100' height='100'>{body}</svg>");
        let d = crate::doc::parse(src.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
        let _ = super::drawn(&d, &src);
        d.estimate_build(&crate::Resources::NONE, &Never).unwrap().work
    };
    let n = 20_000usize;
    let long = |unit: &str| format!("var(--a,{}{unit})", "0".repeat(n));
    let line = |v: &str| format!("<line x1='{v}' y1='{v}' x2='{v}' y2='9' stroke='red'/>");
    let grad = |v: &str| {
        format!(
            "<linearGradient id='g' x1='{v}' x2='9'><stop/><stop offset='1'/></linearGradient><path d='M0 0H9V9H0Z' fill='url(#g)'/>"
        )
    };
    let fx = |v: &str| {
        format!("<filter id='g' x='{v}'><feOffset x='{v}'/></filter><path d='M0 0H9V9H0Z' filter='url(#g)'/>")
    };
    // 値の 1 バイトごとに増える手間（属性の行・グラデーション・filter の項の、どれを落としても変わる。手間の定数を変えたら直す）
    for (name, make, want) in
        [("line", &line as &dyn Fn(&str) -> String, 432u64), ("gradient", &grad, 160), ("filter", &fx, 498)]
    {
        let more = est(&make(&long(""))) - est(&make("var(--a,0)"));
        assert_eq!(more / (n as u64 - 1), want, "{name}");
        // 直に書いたときの増え方を下回らない
        let plain = est(&make(&"0".repeat(n))) - est(&make("0"));
        assert!(more >= plain, "{name}: {more} と {plain}");
    }
    // 中身の同じ写しは、共有する値（長いパス）を 1 度だけ読む
    let uses =
        |c: &dyn Fn(usize) -> String| (0..20).map(|k| format!("<use href='#i' style='{}'/>", c(k))).collect::<String>();
    let part = |fill: &str| format!("<defs><path id='i' d='M0 0{}' fill='{fill}'/></defs>", "C1 2 3 4 5 6".repeat(500));
    let copied = est(&format!("{}{}", part("var(--c)"), uses(&|k| format!("--c:#0000{k:02}"))));
    let plain = est(&format!("{}{}", part("currentColor"), uses(&|k| format!("color:#0000{k:02}"))));
    assert!(copied < plain * 3 / 2, "{copied} と {plain}");
}

/// 参照先の同じ clip-path・mask・filter と、参照先のない filter を `use` ごとに展開しても、見積もりは直に書いた形と同じくらい
/// （同じ部品を使う回数の 2 乗にならない）。
#[test]
fn many_uses_of_one_target_stay_linear() {
    let est = |body: &str| {
        let src = format!("<svg xmlns='http://www.w3.org/2000/svg' width='100' height='100'>{body}</svg>");
        let d = crate::doc::parse(src.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
        d.estimate_build(&crate::Resources::NONE, &Never).unwrap()
    };
    let defs = "<clipPath id='c'><path d='M0 0H9V9H0Z'/></clipPath><mask id='m'><path d='M0 0H9V9H0Z'/></mask><filter \
                id='f'><feOffset dx='1'/></filter><filter id='e'><feOffset dx='2'/></filter>";
    for (prop, value) in [
        ("clip-path", "url(#c)"),
        ("mask", "url(#m)"),
        ("filter", "url(#f)"),
        ("filter", "url(#f) blur(1px) url(#e)"),
        ("filter", "drop-shadow(0 0 2px #0000##)"),
    ] {
        let make = |own: bool| {
            let part = if own { "var(--k)".to_string() } else { value.replace("#0000##", "currentColor") };
            let rects = format!("<rect width='9' height='9' style='{prop}:{part}'/>").repeat(4);
            let uses = (0..3000)
                .map(|k| {
                    let v = value.replace("##", &format!("{:02}", k % 97));
                    format!("<use href='#p' style='{}'/>", if own { format!("--k:{v}") } else { "color:red".into() })
                })
                .collect::<String>();
            format!("<defs>{defs}<g id='p'>{rects}</g></defs>{uses}")
        };
        let (var, plain) = (est(&make(true)), est(&make(false)));
        assert!(var.work < plain.work * 3, "{prop}:{value} {} と {}", var.work, plain.work);
        assert!(var.peak_bytes < plain.peak_bytes * 3, "{prop}:{value} {} と {}", var.peak_bytes, plain.peak_bytes);
    }
}

/// 参照先のない並びは辺を持たないので、同じ部品を輪になる filter で使う `use` があっても、関数だけの filter の側は断らない。参照先の
/// 重なりは残す（`url(#e) url(#e)` は 2 度掛ける）。
#[test]
fn filters_without_references_do_not_mix_with_cycles() {
    let defs = "<filter id='f' x='0' y='0' width='1' height='1'><feImage href='#g'/><feMerge><feMergeNode/><feMergeNode \
                in='SourceGraphic'/></feMerge></filter><filter id='e'><feOffset dx='4'/></filter>";
    let part = |style: &str| format!("<rect width='20' height='20' fill='red' style='{style}'/>");
    same(
        &format!(
            "<defs>{defs}<g id='p'>{}</g></defs><use href='#p' x='30' style='--k:drop-shadow(2px 2px 0 blue)'/><g \
             id='g'><use href='#p' x='60' style='--k:url(#f)'/></g>",
            part("filter:var(--k)")
        ),
        &format!(
            "<g transform='translate(30)'>{}</g><g transform='translate(60)'>{}</g>",
            part("filter:drop-shadow(2px 2px 0 blue)"),
            part("")
        ),
    );
    same(
        &format!(
            "<defs>{defs}<g id='p'>{}</g></defs><use href='#p' style='--k:url(#e)'/><use href='#p' y='30' \
             style='--k:url(#e) url(#e)'/><use href='#p' y='60' style='--k:url(#e)'/>",
            part("filter:var(--k)")
        ),
        &format!(
            "<defs>{defs}</defs><g>{0}</g><g transform='translate(0,30)'>{1}</g><g transform='translate(0,60)'>{0}</g>",
            part("filter:url(#e)"),
            part("filter:url(#e) url(#e)")
        ),
    );
}

/// 展開した参照の並びは、種類と参照先の並びが同じときだけ 1 つにまとめる。
#[test]
fn lists_are_merged_by_their_targets() {
    let lists = |prop: &str, values: &[&str]| {
        let uses = values.iter().map(|v| format!("<use href='#p' style='--k:{v}'/>")).collect::<String>();
        let body = format!(
            "<defs><clipPath id='c'/><clipPath id='d'/><filter id='f'/><filter id='g'/><rect id='p' \
             style='{prop}:var(--k)'/></defs>{uses}"
        );
        with(&body, |d| {
            let p = d.xml.nodes.as_slice().iter().position(|n| n.local.of(d.input) == b"rect").unwrap() as u32;
            let own = d.refs.of(p).iter().map(|e| e.target).collect::<Vec<_>>();
            own.iter().map(|&l| d.refs.of(l).iter().map(|e| e.target).collect::<Vec<_>>()).collect::<Vec<_>>()
        })
    };
    let same = lists("clip-path", &["url(#c)", "url( #c )", "url(\"#c\")", "url(#c) view-box"]);
    assert!(same.len() == 1 && same.iter().all(|l| l.len() == 1), "{same:?}");
    let two = lists("clip-path", &["url(#c)", "url(#d)", "url(#c)", "circle()", "url(#none)"]);
    assert!(two.len() == 2 && two.first() != two.get(1), "{two:?}");
    let filters = lists("filter", &["url(#f) url(#g)", "url(#g) url(#f)", "url(#f)", "url(#f) url(#f)", "blur(1px)"]);
    assert_eq!(filters.iter().map(Vec::len).collect::<Vec<_>>(), [2, 2, 1, 2]);
}

/// `use` の `width`・`height` は、参照先の `svg`・`symbol` の要素の値で展開する。`x`・`y` は `use` の値。
#[test]
fn sizes_of_uses_take_the_values_of_the_target() {
    let r = "<path d='M0 0H100V100H0Z' fill='green'/>";
    let target = |k: &str, css: &str| format!("<defs><{k} id='s' style='{css}'>{r}</{k}></defs>");
    let plain =
        |w: u32, h: u32| format!("<defs><symbol id='s'>{r}</symbol></defs><use href='#s' width='{w}' height='{h}'/>");
    for (css, attrs, want) in [
        ("--b:30", "width='var(--b)' height='60' style='--b:60'", (30, 60)),
        ("--b:30", "width='var(--b)' height='var(--b)'", (30, 30)),
        ("--b:initial", "width='var(--b,20)' height='60' style='--b:60'", (20, 60)),
        ("--b:var(--a)", "width='var(--b)' height='60' style='--a:50;--b:60'", (50, 60)),
        ("", "width='var(--b)' height='60' style='--b:40'", (40, 60)),
        ("--c:9", "width='60' height='var(--b)' style='--b:40'", (60, 40)),
    ] {
        for k in ["symbol", "svg"] {
            same(&format!("{}<use href='#s' {attrs}/>", target(k, css)), &plain(want.0, want.1));
        }
    }
    // 規則で参照先に置いた値（影の木を作る規則と、作らない規則）
    for rule in [".big", "g>.big", "use.big"] {
        same(
            &format!(
                "<style>*{{--size:24px}}{rule}{{--size:48px}}symbol :first-child{{--q:1}}</style><symbol id='s'>{r}\
                 </symbol><g><use class='big' href='#s' width='var(--size)' height='var(--size)' x='var(--size)'/></g>"
            ),
            &format!("<symbol id='s'>{r}</symbol><use href='#s' width='24' height='24' x='48'/>"),
        );
    }
    // 書いてある場所でだけ参照先に当たる規則（写しの中では参照先が根なので、`g>symbol` は当たらない）
    same(
        &format!(
            "<style>*{{--size:24px}}g>symbol{{--size:48px}}</style><g><symbol id='s'>{r}</symbol></g><use href='#s' \
             width='var(--size)' height='var(--size)'/>"
        ),
        &plain(24, 24),
    );
    // 写しの中の `use`。参照先が `g` なら `use` の値（使わない）
    same(
        &format!(
            "<defs><symbol id='s' style='--b:var(--a)'>{r}</symbol><g id='t'><use href='#s' width='var(--b)' \
             height='30'/></g></defs><use href='#t' style='--a:20'/><use href='#t' x='50' style='--a:40'/>"
        ),
        &format!(
            "<symbol id='s'>{r}</symbol><use href='#s' width='20' height='30'/><g transform='translate(50)'><use \
             href='#s' width='40' height='30'/></g>"
        ),
    );
    same(
        "<defs><path id='s' style='--b:9' d='M0 0H20V20H0Z'/></defs><use href='#s' x='var(--b)' y='var(--b)' \
         width='var(--b)' style='--b:30'/>",
        "<path d='M30 30H50V50H30Z'/>",
    );
}

/// `var()` を展開した数学の関数は、組み合わせた字句の全体を計算する（Chrome 159 と同じ）。「-」は壊れた値（`unset`・長さの属性では 0）。
#[test]
fn math_functions_take_expanded_tokens() {
    for (custom, value, px) in [
        // 足し引きの記号の前後の空白は、展開した値の中の空白でもよい。値の前後の空白は落ちる
        ("--x:1", "calc(1px var(--x, + )2px)", "-"),
        ("", "calc(1px var(--x, + )20px)", "-"),
        ("--x:+", "calc(1px var(--x) 20px)", "21"),
        ("--x:10px + 5px", "calc(var(--x)*2)", "20"),
        ("--x:calc(10px + 5px)", "calc(var(--x)*2)", "30"),
        ("--x:10px", "calc(var(--x) + 5%)", "15"),
        ("--x:20", "calc(1px*var(--x)*var(--y,2))", "40"),
        ("--x:20px;--y:var(--x)/2", "calc(var(--y))", "10"),
        ("--x:20px", "calc(var(--x)-5px)", "-"),
        ("--x:var(--z,20px)", "max(var(--x),1em)", "20"),
        ("--x:20px,30px", "max(var(--x))", "30"),
        ("--x:none", "clamp(var(--x),25px,var(--x))", "25"),
        ("--x:nearest", "round(var(--x),23px,10px)", "20"),
        // `5` と `%` は別の字句のまま
        ("--x:5", "calc(10px + var(--x)%)", "-"),
        ("--x:infinity", "min(1px*var(--x),25px)", "25"),
        ("--x:sign(-1px)", "calc(-20px*var(--x))", "20"),
        ("--x:20px", "CALC(VAR(--x) + 1PX)", "21"),
        ("--x:20px", "calc(var(--x)*1px)", "-"),
    ] {
        let at = |a: &str| format!("<path d='M0 70H90V90H0Z'/><rect y='10' height='50' {a}/>");
        let zero = if px == "-" { "0" } else { px };
        same(&format!("<g style='{custom}'>{}</g>", at(&format!("width='{value}'"))), &at(&format!("width='{zero}'")));
        same(
            &format!("<g style='{custom}'>{}</g>", at(&format!("width='30' style='x:7px;x:{value}'"))),
            &at(&format!("width='30' x='{zero}'")),
        );
        same(
            &format!(
                "<g style='{custom}'><line x1='{value}' x2='90' y1='20' y2='20' stroke='red' stroke-width='9'/></g>"
            ),
            &format!("<line x1='{zero}' x2='90' y1='20' y2='20' stroke='red' stroke-width='9'/>"),
        );
    }
}
