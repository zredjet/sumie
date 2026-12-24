//! 長さの属性の `var()` の試験。どの組も、Chrome 159 で、`var()` の形と値を直に書いた形が同じ絵になる（83 組を測った）。

use super::pixels;
use crate::cancel::Never;
use crate::error::{Error, InvalidReason};
use crate::style::ParseOptions;

const STOPS: &str = "<stop stop-color='red'/><stop offset='1' stop-color='blue'/>";
const FILL: &str = "<rect width='100' height='100' fill='url(#g)'/>";
const TILE: &str = "<path d='M0 0H20V20H0Z' fill='red'/>";
const SYMBOL: &str = "<symbol id='s' viewBox='0 0 10 10'><path d='M0 0H10V10H0Z' fill='red'/></symbol>";

/// `--a:25px`・`--p:30%`・`--k:red` のある所に書いた `var` と、直に書いた `plain` の絵が同じ。
fn check(var: &str, plain: &str) {
    let got = pixels(&format!("<g style='--a:25px;--p:30%;--k:red'>{var}</g>"));
    assert!(got == pixels(plain), "{var}");
}

/// `at` を属性の並びとして `make` に入れた形どうし。
fn each(make: impl Fn(&str) -> String, cases: &[(&str, &str)]) {
    for (var, plain) in cases {
        check(&make(var), &make(plain));
    }
}

#[test]
fn line_ends() {
    let line = |v: &str| format!("<line x1='10' y1='10' x2='{v}' y2='50' stroke='red' stroke-width='6'/>");
    each(
        line,
        &[
            ("var(--a)", "25px"),
            ("var(--p)", "30%"),
            (" VAR(--a) ", "25"),
            ("var(--n,60)", "60"),
            ("var(--n,-20)", "-20"),
            // 使うときに壊れた値は 0
            ("var(--n)", "0"),
            ("var(--k)", "0"),
            ("var(--n,)", "0"),
            ("var(--n,inherit)", "0"),
            ("var(--a)x", "0"),
            ("var(--a) var(--a)", "0"),
            // 書き方の壊れた値は既定の値（line は 0）
            ("var(n)", "0"),
            ("var(--a) !important", "0"),
        ],
    );
    // em は使う要素の文字の大きさで
    check(&format!("<g style='--e:2em;font-size:10px'>{}</g>", line("var(--e)")), &line("20"));
}

#[test]
fn gradients() {
    each(
        |v| format!("<linearGradient id='g' x2='{v}'>{STOPS}</linearGradient>{FILL}"),
        &[
            ("var(--p)", "30%"),
            ("var(--n,.5)", ".5"),
            ("var(--n)", "0"),
            ("var(--n,red)", "0"),
            ("var(n)", "100%"),
            ("var(--n,30%) !important", "100%"),
        ],
    );
    each(
        |v| format!("<radialGradient id='g' {v}>{STOPS}</radialGradient>{FILL}"),
        &[
            ("r='var(--p)'", "r='30%'"),
            ("r='var(--n)'", "r='0'"),
            ("r='var(r)'", "r='50%'"),
            ("r='var(--n,-40%)'", "r='-40%'"),
            ("cx='var(--p)' cy='var(--n)'", "cx='30%' cy='0'"),
            ("fx='var(--p)'", "fx='30%'"),
            ("fx='var(--n)'", "fx='0'"),
            ("fr='var(--n,20%)'", "fr='20%'"),
        ],
    );
    // 塗る要素の値は使わない
    check(
        &format!("<linearGradient id='g' x2='var(--b,20%)'>{STOPS}</linearGradient><g style='--b:80%'>{FILL}</g>"),
        &format!("<linearGradient id='g' x2='20%'>{STOPS}</linearGradient>{FILL}"),
    );
}

/// `href` で受け継ぐ属性は、参照する側の値で展開する。
#[test]
fn inherited_attributes_use_the_referencing_element() {
    let lin = |v: &str| format!("<linearGradient id='g' {v}>{STOPS}</linearGradient>{FILL}");
    check(
        &format!(
            "<linearGradient id='h' x2='var(--n,20%)'>{STOPS}</linearGradient><g style='--n:80%'><linearGradient id='g' \
             href='#h'/></g>{FILL}"
        ),
        &lin("x2='80%'"),
    );
    check(
        &format!(
            "<linearGradient id='k' x2='var(--n,20%)' y2='var(--m,50%)'>{STOPS}</linearGradient><linearGradient id='h' \
             href='#k' y2='30%' style='--n:10%'/><g style='--n:60%;--m:90%'><linearGradient id='g' \
             href='#h'/></g>{FILL}"
        ),
        &lin("x2='60%' y2='30%'"),
    );
    check(
        &format!(
            "<linearGradient id='h' x2='var(--n)' style='--n:50%'>{STOPS}</linearGradient><linearGradient id='g' \
             href='#h'/>{FILL}"
        ),
        &lin("x2='0'"),
    );
    // 自分に書いた壊れた値は、参照先に進まない。書き方の壊れた値は、直に書いた読めない値と同じ
    let own = |v: &str| {
        format!(
            "<linearGradient id='h' x2='50%'>{STOPS}</linearGradient><linearGradient id='g' href='#h' \
             x2='{v}'/>{FILL}"
        )
    };
    check(&own("var(--n)"), &lin("x2='0'"));
    check(&own("var(n)"), &own("foo"));
    // 種類の違うグラデーションを挟んだ鎖
    let mixed = |r: &str| {
        format!(
            "<radialGradient id='k' r='{r}'>{STOPS}</radialGradient><linearGradient id='h' href='#k'/><g \
             style='--n:80%'><radialGradient id='g' href='#h'/></g>{FILL}"
        )
    };
    check(&mixed("var(--n,20%)"), &mixed("80%"));
    check(
        &format!(
            "<pattern id='h' width='var(--n,20)' height='30' patternUnits='userSpaceOnUse'>{TILE}</pattern><g \
             style='--n:40px'><pattern id='g' href='#h'/></g>{FILL}"
        ),
        &format!("<pattern id='g' width='40' height='30' patternUnits='userSpaceOnUse'>{TILE}</pattern>{FILL}"),
    );
}

#[test]
fn regions_and_markers() {
    each(
        |v| format!("<pattern id='g' patternUnits='userSpaceOnUse' {v}>{TILE}</pattern>{FILL}"),
        &[
            ("width='var(--a)' height='var(--a)'", "width='25' height='25'"),
            ("x='var(--n,5)' y='var(--n)' width='30' height='30'", "x='5' y='0' width='30' height='30'"),
            ("width='var(--n)' height='30'", "width='0' height='30'"),
        ],
    );
    let target = |v: &str| format!("<rect x='20' y='20' width='50' height='50' {v}/>");
    each(
        |v| format!("<mask id='m' {v}><rect width='100' height='100' fill='#fff'/></mask>{}", target("mask='url(#m)'")),
        &[
            ("x='var(--p)'", "x='30%'"),
            ("width='var(--p)'", "width='30%'"),
            ("width='var(--n)'", "width='0'"),
            ("x='var(--n)'", "x='0'"),
            ("height='var(--k)'", "height='0'"),
            ("height='var(k)'", "height='120%'"),
        ],
    );
    let filter = |v: &str, prim: &str| {
        format!("<filter id='f' {v}><feFlood flood-color='red' {prim}/></filter>{}", target("filter='url(#f)'"))
    };
    each(
        |v| filter(v, ""),
        &[
            ("x='var(--p)'", "x='30%'"),
            ("width='var(--n)'", "width='0'"),
            ("x='var(--n)' height='var(--p)'", "x='0' height='30%'"),
            ("height='var(k)'", "height='120%'"),
        ],
    );
    each(
        |v| filter("", v),
        &[
            ("x='var(--a)' width='var(--a)'", "x='25' width='25'"),
            ("x='var(--n)'", "x='0'"),
            ("width='var(--n)'", "width='0'"),
            ("width='var(w)'", ""),
            ("height='var(--p)'", "height='30%'"),
        ],
    );
    each(
        |v| {
            format!(
                "<marker id='m' {v}><path d='M0 0H9V9H0Z' fill='red'/></marker><path d='M20 20H60' stroke='blue' \
                 marker-end='url(#m)' marker-start='url(#m)' stroke-width='2'/>"
            )
        },
        &[
            ("markerWidth='var(--n,5)'", "markerWidth='5'"),
            ("markerWidth='var(--n)'", "markerWidth='0'"),
            ("markerWidth='var(n)'", ""),
            ("markerHeight='var(--n)' overflow='visible'", "markerHeight='0' overflow='visible'"),
            ("refX='var(--n,5)' refY='var(--n)'", "refX='5' refY='0'"),
            ("refX='var(--p)' markerWidth='9' markerHeight='9'", "refX='30%' markerWidth='9' markerHeight='9'"),
            ("refX='var(--n,center)'", "refX='0'"),
        ],
    );
}

#[test]
fn viewports() {
    each(
        |v| format!("{SYMBOL}<use href='#s' {v}/>"),
        &[
            ("x='var(--a)' width='20' height='20'", "x='25' width='20' height='20'"),
            ("x='var(--n)' width='20' height='20'", "x='0' width='20' height='20'"),
            ("width='var(--a)' height='var(--p)'", "width='25' height='30%'"),
            ("width='var(--n)' height='50'", "width='0' height='50'"),
            ("width='var(--n,red)'", "width='0'"),
            ("width='var(n)' height='50'", "width='foo' height='50'"),
        ],
    );
    each(
        |v| format!("<svg {v}><path d='M0 0H90V90H0Z' fill='red'/></svg>"),
        &[
            ("x='var(--a)' y='var(--p)'", "x='25' y='30%'"),
            ("width='var(--a)' height='var(--p)'", "width='25' height='30%'"),
            ("width='var(--n)' height='50'", "width='0' height='50'"),
            ("width='var(--n)' height='50' overflow='visible'", "width='0' height='50' overflow='visible'"),
            ("width='var(n)' height='50'", "width='foo' height='50'"),
            ("width='var(--n,-20)' height='50'", "width='-20' height='50'"),
        ],
    );
    check(
        "<svg width='var(--a)' height='50'><rect width='40%' height='50%' fill='red'/></svg>",
        "<rect width='10' height='25' fill='red'/>",
    );
}

/// `use` の中身の属性は、`use` の場所の値で。
#[test]
fn copies_expand_attributes() {
    let sym = |id: &str, v: &str| {
        format!("<symbol id='{id}' viewBox='0 0 10 10' {v}><path d='M0 0H10V10H0Z' fill='red'/></symbol>")
    };
    check(
        &format!(
            "{}<use href='#s' style='--w:40px;--h:30px'/><use href='#s' x='50' style='--h:10px'/><use href='#s' y='50' \
             style='--h:20px;--x:30px'/>",
            sym("s", "width='var(--w,20)' height='var(--h)' x='var(--x,3)'")
        ),
        &format!(
            "{}{}{}<use href='#s'/><use href='#t' x='50'/><use href='#u' y='50'/>",
            sym("s", "width='40' height='30' x='3'"),
            sym("t", "width='20' height='10' x='3'"),
            sym("u", "width='20' height='20' x='30'")
        ),
    );
    check(
        "<defs><path id='p' d='M0 0H20V20H0Z' fill='red'/><g id='o'><use href='#p' x='var(--x,5)' \
         y='var(--y)'/></g></defs><use href='#o' style='--x:30px'/><use href='#o' style='--y:40px'/><use href='#o' \
         y='10' style='--y:60px;--x:50%'/>",
        "<path d='M30 0H50V20H30Z M5 40H25V60H5Z M50 70H70V90H50Z' fill='red'/>",
    );
    check(
        "<defs><line id='p' x2='var(--x,5)' y1='var(--y)' y2='var(--y)' stroke='red' stroke-width='8'/></defs><use \
         href='#p' style='--x:30px;--y:10px'/><use href='#p' style='--y:40px'/><use href='#p' \
         style='--y:60px;--x:80%'/>",
        "<g stroke='red' stroke-width='8'><path d='M0 10H30'/><path d='M0 40H5'/><path d='M0 60H80'/></g>",
    );
}

/// `var()` の効かない属性は、読めない値と同じ。
#[test]
fn other_attributes_do_not_take_var() {
    check(
        &format!("<linearGradient id='g'>{}</linearGradient>{FILL}", STOPS.replace("'1'", "'var(--n,1)'")),
        &format!("<linearGradient id='g'>{}</linearGradient>{FILL}", STOPS.replace("'1'", "'0'")),
    );
    let svg = |v: &str| format!("<svg {v} width='50' height='50'><path d='M0 0H10V10H0Z'/></svg>");
    check(&svg("viewBox='var(--n,0 0 10 10)'"), &svg(""));
}

/// 根の svg（属性 `at`、中に `body`）の大きさ（None は `InvalidReason::Size` で断る）。
fn root_size(at: &str, body: &str) -> Option<(f64, f64)> {
    let src = format!("<svg xmlns='http://www.w3.org/2000/svg' {at}>{body}</svg>");
    let mut opts = ParseOptions::DEFAULT;
    opts.style.font_size = 16.0;
    match crate::doc::parse(src.as_bytes(), &opts, &Never) {
        Ok(d) => {
            let mut w = crate::doc::Watch::default();
            crate::doc::parse_watch(src.as_bytes(), &opts, &Never, &mut w).unwrap();
            assert!(w.max_spend < crate::budget::CANCEL_INTERVAL && !w.over_released, "{at}");
            d.size.known().map(|s| (s.width, s.height))
        }
        Err(Error::Invalid(i)) if i.reason == InvalidReason::Size => None,
        Err(e) => panic!("{at}: {e:?}"),
    }
}

/// 根の幅と高さ（Chrome 159 の `<img>` の `naturalWidth`・`naturalHeight` で測った。0 は sumie では大きさの誤り）。
#[test]
fn root_sizes() {
    let vb = "viewBox='0 0 10 20'";
    for (at, want) in [
        ("width='var(--w)' height='var(--h)' style='--w:70px;--h:30px'", Some((70.0, 30.0))),
        ("width='var(--w,40)' height='30'", Some((40.0, 30.0))),
        ("width='var(--w)' height='30' style='--w:2em;font-size:20px'", Some((40.0, 30.0))),
        ("width='var(--w)' height='30' style='--w:2em;--f:20px;font-size:var(--f)'", Some((40.0, 30.0))),
        ("width='var(--w)' height='30' style='--w:1in'", Some((96.0, 30.0))),
        // 片方だけなら viewBox の比
        ("width='var(--w)' viewBox='0 0 10 20' style='--w:70px'", Some((70.0, 140.0))),
        // 書き方の壊れた値は、書いていないのと同じ
        ("width='var(w)' height='50' viewBox='0 0 10 20'", Some((25.0, 50.0))),
        // 親の大きさに依る値は、直に書いたのと同じに viewBox から
        ("width='var(--n,100%)' height='var(--n,100%)' viewBox='0 0 10 20'", Some((10.0, 20.0))),
        ("width='var(--n,50%)' height='30' viewBox='0 0 10 20'", Some((5.0, 30.0))),
        ("width='var(--n,10vw)' height='30' viewBox='0 0 10 20'", Some((15.0, 30.0))),
        ("width='var(--n,0%)' height='30' viewBox='0 0 10 20'", None),
        // 使うときに壊れた値・読めない値・負の値は、書いていないのと同じ
        ("width='var(--n)' height='var(--n)' viewBox='0 0 10 20'", Some((10.0, 20.0))),
        ("width='var(--n)' height='30' viewBox='0 0 10 20'", Some((15.0, 30.0))),
        ("width='30' height='var(--n)' viewBox='0 0 10 20'", Some((30.0, 60.0))),
        ("width='var(--n,auto)' height='30' viewBox='0 0 10 20'", Some((15.0, 30.0))),
        ("width='var(--n,red)' height='30' viewBox='0 0 10 20'", Some((15.0, 30.0))),
        ("width='var(--n,-50%)' height='30' viewBox='0 0 10 20'", Some((15.0, 30.0))),
        ("width='var(--n,-40px)' height='30' viewBox='0 0 10 20'", Some((15.0, 30.0))),
        ("width='var(--n,0)' height='30' viewBox='0 0 10 20'", None),
        ("width='var(--n,-40px)' height='30'", None),
        ("width='var(--n,red)' height='30'", None),
        ("width='30' height='var(--n)'", None),
    ] {
        assert_eq!(root_size(at, ""), want, "{at}");
    }
    // 展開した値は、直に書いたのと同じ大きさ（viewBox がなければ中身で決める）
    for v in ["100%", "50%", "10vw", "3dvh", "2em", "1cm", "7", "auto", "red", "1px 2px"] {
        for rest in ["height='30'", "height='30' viewBox='0 0 10 20'", "viewBox='0 0 10 20'", "height='50%'", ""] {
            let body = "<rect width='40%' height='9'/>";
            let sizes = [format!("width='{v}'"), format!("width='var(--n,{v})'")].map(|w| {
                let src = format!("<svg xmlns='http://www.w3.org/2000/svg' {w} {rest}>{body}</svg>");
                let d = crate::doc::parse(src.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
                let t = d.build(&crate::Resources::NONE, &Never).unwrap();
                t.pixel_size(1.0).unwrap()
            });
            assert_eq!(sizes[0], sizes[1], "{v} {rest}");
        }
    }
    // `@media` は、決まる前の大きさ（0 × 0）で照らす
    let media = |q: &str| {
        root_size(
            &format!("{vb} width='var(--w,40)' height='30'"),
            &format!("<style>@media {q}{{svg{{--w:60px}}}}</style>"),
        )
    };
    for (q, w) in [
        ("screen", 60.0),
        ("(min-width:1px)", 40.0),
        ("(max-width:5px)", 60.0),
        ("(width:0)", 60.0),
        ("(min-height:1px)", 40.0),
        ("(prefers-color-scheme:light)", 60.0),
    ] {
        assert_eq!(media(q), Some((w, 30.0)), "{q}");
    }
    // 決めた大きさは、中身の `@media`・vw の基準になる
    let src = "<svg xmlns='http://www.w3.org/2000/svg' width='var(--w)' height='30' style='--w:70px'><style>@media \
               (width:70px){path{fill:red}}</style><path/></svg>";
    let d = crate::doc::parse(src.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
    assert_eq!(d.media_size, Some((70.0, 30.0)));
    let id = crate::style::props::lookup(b"fill", false);
    assert!((0..d.xml.nodes.len() as u32).any(|i| d.styles.of(i).iter().any(|s| Some(s.prop) == id)));
}
