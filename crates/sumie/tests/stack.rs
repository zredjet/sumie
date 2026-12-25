//! 小さいスタック（128 KiB）の試験（NFR-03）。debug と release の両方で回す（CI は `cargo test --release` も回す）。
//! スタックがあふれたらプロセスごと落ちるので、落ちずに終われば通る。M1 は 10 万段の入れ子・参照の鎖・セレクタの
//! 結合子・括弧と規則の入れ子を、読む段の全体と木を作る段の見積もりに通す（Kura の攻撃の例は tests/attacks.rs も
//! 小さなスタックで回す）。木を作る・描く段ができたら、同じ例を最後まで通す。

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::arithmetic_side_effects
)]

use sumie::Limits;
use sumie::fuzzing::{Check, mem_ops, xml_parse_with};
use sumie_testkit::stack::on_small_stack;

#[test]
fn mem_ops_on_a_small_stack() {
    // 大きな上限で、伸ばす・並べ替える（8.5 万個。並べ替えは再帰しない）
    let mut ops = vec![23u8, 19];
    for i in 0..5000u32 {
        ops.extend_from_slice(&[1, 16, 0, (i % 251) as u8]);
    }
    ops.extend_from_slice(&[7, 0, 7, 3, 11, 0, 11, 7, 7, 1]);
    let out = on_small_stack(move || mem_ops(&ops));
    assert_eq!(out.check, Check::Ok);
    assert!(!out.limited, "上限で止まった：{out:?}");
    assert!(out.work > 100_000);
}

/// 書体の数の頭打ちを超える TTC を、小さなスタックで集まりにする（表の一覧は 1 書体ずつスタックに置く）。
#[test]
fn font_set_on_a_small_stack() {
    use sumie_testkit::font_gen::{FontBuilder, collection, seeds};
    let many = collection(&vec![FontBuilder::new(1000, &[(500, 0), (600, 1)]); 300]);
    let run = |file: Vec<u8>| {
        let source = sumie::FontSource { key: sumie::FontKey([1; 32]), data: std::sync::Arc::new(file) };
        on_small_stack(move || sumie::fuzzing::font_sfnt(&source))
    };
    let out = run(many);
    assert_eq!((out.check, out.faces, out.skipped), (Check::Ok, 256, 1));
    let stores: usize = seeds()
        .into_iter()
        .map(|(name, file)| {
            let out = run(file);
            assert_eq!(out.check, Check::Ok, "{name}");
            out.stores
        })
        .sum();
    assert!(stores >= 9, "{stores}");
}

/// 10 万段の入れ子の XML を、上限を広げて 128 KiB のスタックで読む（歩きは再帰しない）。
#[test]
fn xml_deep_nesting_on_a_small_stack() {
    let n = 100_000;
    let mut src = String::from("<svg xmlns=\"http://www.w3.org/2000/svg\">");
    for _ in 0..n {
        src.push_str("<g a=\"1\">");
    }
    for _ in 0..n {
        src.push_str("</g>");
    }
    src.push_str("</svg>");
    let limits = Limits { depth: 200_000, nodes: 400_000, ..Limits::DEFAULT };
    let out = on_small_stack(move || xml_parse_with(src.as_bytes(), &limits));
    assert_eq!(out.check, Check::Ok, "{out:?}");
    assert_eq!(out.nodes, Some(n + 1), "{out:?}");
}

/// 公開の口（estimate_parse・parse）でも、深い入れ子を小さなスタックで読める（読む段の全体の段が増えても見張る）。
#[test]
fn parse_deep_nesting_on_a_small_stack() {
    let n = 100_000;
    let src = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\"><style>g {{ fill: red }}</style>{}{}</svg>",
        "<g a=\"1\">".repeat(n),
        "</g>".repeat(n)
    );
    let opts = sumie::ParseOptions {
        limits: Limits { depth: 200_000, nodes: 400_000, ..Limits::DEFAULT },
        ..sumie::ParseOptions::DEFAULT
    };
    let (e, p) = on_small_stack(move || {
        let e = sumie::estimate_parse(src.as_bytes(), &opts, &sumie::Never).map(|_| ());
        let p = sumie::parse(src.as_bytes(), &opts, &sumie::Never).map(|_| ());
        (e, p)
    });
    assert_eq!((e, p), (Ok(()), Ok(())));
}

/// estimate_parse・parse と、木を作る段から描く段まで（estimate_build・build・計画・4 × 4 の範囲を描く）の結果（読めなければ
/// 後ろは None）。
type Stages = (Result<(), sumie::Error>, Result<(), sumie::Error>, Option<Result<(), sumie::Error>>);

/// 読む段の全体（estimate_parse・parse）と、木を作る段・計画・描く段を 128 KiB のスタックで通し、結果を返す（単位 3 の
/// 2 回目のレビュー：木を作る段そのものも小さなスタックで通す）。
fn parse_small(src: String, limits: Limits) -> Stages {
    let opts = sumie::ParseOptions { limits, ..sumie::ParseOptions::DEFAULT };
    on_small_stack(move || {
        let e = sumie::estimate_parse(src.as_bytes(), &opts, &sumie::Never).map(|_| ());
        let p = sumie::parse(src.as_bytes(), &opts, &sumie::Never);
        let b = p.as_ref().ok().map(|d| {
            d.estimate_build(&sumie::Resources::NONE, &sumie::Never)?;
            let t = d.build(&sumie::Resources::NONE, &sumie::Never)?;
            let plan = t.plan(&sumie::RenderOptions::DEFAULT, &sumie::Never)?;
            let size = plan.pixel_size();
            let rect = sumie::PixelRect { x: 0, y: 0, width: size.width.min(4), height: size.height.min(4) };
            let mut px = vec![0u8; rect.width as usize * rect.height as usize * 4];
            let mut out = sumie::PixmapMut::new(&mut px, rect.width, rect.height, rect.width as usize * 4)?;
            plan.render_region(rect, &mut out, &sumie::Never)
        });
        (e, p.map(|_| ()), b)
    })
}

/// `var()` の鎖・輪・代わりの値の入れ子と、`use` の写しの入れ子が 10 万段でも、展開は再帰しない。
#[test]
fn var_chains_on_a_small_stack() {
    let n = 100_000;
    let svg = |body: String| format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"4\" height=\"4\">{body}</svg>");
    let rect = |fill: String| format!("<rect width=\"4\" height=\"4\" style=\"fill:{fill}\"/>");
    let names = |first: &str| {
        let mut s = format!("--a0:{first};");
        (1..n).for_each(|i| s.push_str(&format!("--a{i}:var(--a{});", i - 1)));
        s
    };
    let last = format!("var(--a{})", n - 1);
    let chain = svg(format!("<g style=\"{}\">{}</g>", names("red"), rect(last.clone())));
    let ring = svg(format!("<g style=\"{}\">{}</g>", names(&last), rect(last)));
    let nested = svg(rect(format!("{}red{}", "var(--x,".repeat(n), ")".repeat(n))));
    let mut uses = String::from("<defs><rect id=\"u0\" width=\"4\" height=\"4\" fill=\"var(--c)\"/>");
    (1..n).for_each(|i| uses.push_str(&format!("<g id=\"u{i}\"><use href=\"#u{}\"/></g>", i - 1)));
    uses.push_str(&format!("</defs><use href=\"#u{}\" style=\"--c:red\"/>", n - 1));
    for src in [chain, ring, nested, svg(uses)] {
        assert_eq!(parse_small(src, Limits::DEFAULT), (Ok(()), Ok(()), Some(Ok(()))));
    }
}

/// 参照の鎖（use・pattern の href・gradient の href・受け継ぐ塗り）が 10 万段でも、輪を探す・展開の数を数える歩きは
/// 再帰しない。
#[test]
fn reference_chains_on_a_small_stack() {
    let n = 100_000;
    let x = "xmlns=\"http://www.w3.org/2000/svg\" width=\"4\" height=\"4\"";
    let mut uses = format!("<svg {x}><defs><rect id=\"u0\"/>");
    let mut pats = format!("<svg {x}><defs><pattern id=\"p0\"/>");
    // グラデーションの鎖は先に stop を置き、大きさのある図形で塗る（木を作る段が 10 万段の鎖を解く）
    let mut grads = format!(
        "<svg {x}><defs><linearGradient id=\"g0\"><stop offset=\"0\" stop-color=\"red\"/><stop offset=\"1\" stop-color=\"blue\"/></linearGradient>"
    );
    for i in 1..n {
        uses.push_str(&format!("<g id=\"u{i}\"><use href=\"#u{}\"/></g>", i - 1));
        pats.push_str(&format!("<pattern id=\"p{i}\"><rect fill=\"url(#p{})\"/></pattern>", i - 1));
        grads.push_str(&format!("<linearGradient id=\"g{i}\" href=\"#g{}\"/>", i - 1));
    }
    uses.push_str(&format!("</defs><use href=\"#u{}\"/></svg>", n - 1));
    pats.push_str(&format!("</defs><rect fill=\"url(#p{})\"/></svg>", n - 1));
    grads.push_str(&format!("</defs><rect width=\"4\" height=\"4\" fill=\"url(#g{})\"/></svg>", n - 1));
    // defs の中の鎖は描く参照の分だけ数えるので、展開の数は 2n ほどで上限の内
    for src in [uses, pats, grads] {
        assert_eq!(parse_small(src, Limits::DEFAULT), (Ok(()), Ok(()), Some(Ok(()))));
    }
    // 輪の鎖（最後が最初を指す）
    let mut ring = format!("<svg {x}><defs>");
    for i in 0..n {
        ring.push_str(&format!("<g id=\"r{i}\"><use href=\"#r{}\"/></g>", (i + 1) % n));
    }
    ring.push_str("</defs><use href=\"#r0\"/></svg>");
    assert_eq!(parse_small(ring, Limits::DEFAULT), (Ok(()), Ok(()), Some(Ok(()))));
}

/// 長いセレクタ（結合子 10 万・`:is()`・`:not()` の入れ子）・入れ子の括弧・入れ子の規則を、小さなスタックで読む。
#[test]
fn long_selectors_on_a_small_stack() {
    let n = 100_000;
    let doc = |css: String| {
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"4\" height=\"4\"><style>{css}</style>{}<rect/>{}</svg>",
            "<g>".repeat(10),
            "</g>".repeat(10)
        )
    };
    let cases = [
        format!("{}rect{{fill:red}}", "g ".repeat(n)),
        format!("{}rect{{fill:red}}", "g>".repeat(n)),
        format!("{}rect{{fill:red}}", "g~".repeat(n)),
        format!("{}rect{}{{fill:red}}", ":is(".repeat(10_000), ")".repeat(10_000)),
        format!("{}rect{}{{fill:red}}", ":not(".repeat(10_000), ")".repeat(10_000)),
        format!("rect{{fill:{}red{}}}", "(".repeat(n), ")".repeat(n)),
        format!("rect{{fill:{}red}}", "[".repeat(n)),
        format!("{}rect{{fill:red}}{}", "g{".repeat(n), "}".repeat(n)),
        format!("@media {}screen{} {{rect{{fill:red}}}}", "(".repeat(n), ")".repeat(n)),
        format!("@supports {}(fill:red){} {{rect{{fill:red}}}}", "not (".repeat(10_000), ")".repeat(10_000)),
        format!("{}rect{{fill:red}}{}", "@scope(g){".repeat(10_000), "}".repeat(10_000)),
        format!("{}fill:red{}", "@scope{".repeat(n), "}".repeat(n)),
        format!("@scope({}g){{rect{{fill:red}}}}", "g ".repeat(n)),
        format!("@scope(g)to{}g{}{{rect{{fill:red}}}}", "(".repeat(n), ")".repeat(n)),
    ];
    for css in cases {
        let head: String = css.chars().take(40).collect();
        let (e, p, _) = parse_small(doc(css), Limits::DEFAULT);
        // 読むか断る。断るなら estimate_parse と parse が同じ誤り
        match (&e, &p) {
            (Ok(()), Ok(())) => {}
            (Err(a), Err(b)) => assert_eq!(a, b, "{head}"),
            _ => panic!("{head}：{e:?} {p:?}"),
        }
    }
}

/// 実体の参照の鎖（実体の中の参照は断るので、鎖は 1 段だけ）と、深い入れ子の属性の値の参照。
#[test]
fn entity_references_on_a_small_stack() {
    let ents: String = (0..10_000).map(|i| format!("<!ENTITY e{i} \"v{i}\">")).collect();
    let refs: String = (0..10_000).map(|i| format!("&e{i};")).collect();
    let src = format!(
        "<!DOCTYPE svg [{ents}]><svg xmlns=\"http://www.w3.org/2000/svg\" width=\"4\" height=\"4\"><desc>{refs}</desc>{}<rect class=\"{refs}\"/>{}</svg>",
        "<g>".repeat(1000),
        "</g>".repeat(1000)
    );
    let (e, p, _) = parse_small(src, Limits::DEFAULT);
    assert_eq!((e, p), (Ok(()), Ok(())));
}

/// 計算した値のたどり（`doc::walk`）も 10 万段の入れ子を 128 KiB のスタックで回る（文書の 1 回目のレビュー）。
#[test]
fn computed_walk_deep_nesting_on_a_small_stack() {
    let n = 100_000;
    let src = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\"><style>g {{ fill: red }}</style>{}<rect/>{}</svg>",
        "<g transform=\"translate(1 0)\" stroke-width=\"10%\">".repeat(n),
        "</g>".repeat(n)
    );
    let opts = sumie::ParseOptions {
        limits: Limits { depth: 200_000, nodes: 400_000, ..Limits::DEFAULT },
        ..sumie::ParseOptions::DEFAULT
    };
    let count = on_small_stack(move || {
        let d = sumie::parse(src.as_bytes(), &opts, &sumie::Never).unwrap();
        let mut count = 0usize;
        sumie::fuzzing::computed_values(&d, &mut |_| count += 1).unwrap();
        count
    });
    assert_eq!(count, n + 3);
}

/// 文字のたどり（`doc::textflow`）は、2 万段の入れ子の tspan・`a` と、長い 1 つの文と、深い群の中の text を 128 KiB のスタックで
/// 回る（M5 の単位 S）。
#[test]
fn text_flow_on_a_small_stack() {
    let n = 20_000;
    let body = |open: &str, close: &str, inner: &str| {
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\">{}{inner}{}</svg>",
            open.repeat(n),
            close.repeat(n)
        )
    };
    let tspans = body("<tspan dx=\"1\">a <a>", "</a></tspan>", "b").replacen("<tspan", "<text><tspan", 1);
    let tspans = tspans.replace("</svg>", "</text></svg>");
    let long = format!("<text style=\"text-transform:capitalize\">{}</text>", "ab c ".repeat(n));
    let cases = [
        (tspans, n + 1),
        (body("", "", &long), 5 * n - 1),
        (body("<g font-size=\"90%\">", "</g>", "<text>ab</text>"), 2),
    ];
    for (src, want) in cases {
        let opts = sumie::ParseOptions {
            limits: Limits { depth: 200_000, nodes: 400_000, ..Limits::DEFAULT },
            ..sumie::ParseOptions::DEFAULT
        };
        let count = on_small_stack(move || {
            let d = sumie::parse(src.as_bytes(), &opts, &sumie::Never).unwrap();
            let mut count = 0usize;
            sumie::fuzzing::text_flows(&d, &mut |p| {
                count += usize::from(matches!(p, sumie::fuzzing::FlowPart::Char { .. }));
            })
            .unwrap();
            count
        });
        assert!(count >= want, "{count} {want}");
    }
}

/// 文字を組んで木を作る（公開の口で。計画の段はまだ文字を断る）：`text` の中の要素の値（変形・効果・塗りの計算は深い）・要素の深い
/// 入れ子・型紙の中の文字。
#[test]
fn text_build_on_a_small_stack() {
    let data =
        std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fonts/resvg/NotoSans-Regular.ttf")).unwrap();
    let source = sumie::FontSource { key: sumie::FontKey([0; 32]), data: std::sync::Arc::new(data) };
    let fonts = sumie::FontSet::new(&[source], &sumie::FontLimits::DEFAULT, &sumie::Never).unwrap();
    let fonts = std::sync::Arc::new(fonts);
    // 計算の深い値を 1 つずつ（まだ描かないものは断るが、断るまでの深さは同じ）
    let values = [
        "transform:rotate(calc(10deg + 5deg)) translate(calc(1px + 5%), 2em) skewX(9deg)",
        "transform-origin:calc(5% + 1px) 3px;translate:calc(1px + 5%) 2px;rotate:calc(9deg * 2);scale:2 calc(1 + 2)",
        "clip-path:polygon(0 0, 50% 0, 0 100%)",
        "clip-path:inset(calc(1px + 1em) round 3px)",
        "filter:drop-shadow(1px calc(2px + 1em) 3px red) blur(1px)",
        "mask:url(#m)",
        "fill:url(#p) rgb(calc(1 + 2) 3 4)",
        "stroke:hsl(calc(10deg + 5deg) 50% 50%);stroke-dasharray:calc(1px + 1em) 5%",
        "font:italic 700 calc(9px + 1em)/calc(1 + 2) 'Noto Sans', serif;font-variation-settings:'wght' calc(100 + 200)",
        "letter-spacing:calc(1px + 1em);word-spacing:5%;font-size-adjust:from-font",
    ];
    let n = 20_000;
    let mut cases = vec![
        format!("<text>{}b{}</text>", "<tspan opacity=\".5\">a<a>".repeat(n), "</a></tspan>".repeat(n)),
        format!("{}<text>ab</text>{}", "<g font-size=\"90%\">".repeat(n), "</g>".repeat(n)),
    ];
    for v in values {
        let own = format!("style=\"{v}\" transform=\"rotate(10) matrix(1 0 0 1 5 6)\" rotate=\"4 5 6\"");
        let text = format!("<text y=\"5\" {own}>a<tspan {own}>b<a {own}>c</a></tspan></text>");
        cases.push(format!(
            "<mask id=\"m\"><text>m</text></mask><pattern id=\"p\" width=\"5\" height=\"5\"><text>p</text></pattern>\
             <mask id=\"n\"><g {own}>{text}</g></mask><g {own}>{text}</g><rect width=\"9\" height=\"9\" mask=\"url(#n)\"/>"
        ));
    }
    let all = cases.len();
    let mut built = 0;
    for body in cases {
        let src = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"99\" height=\"99\">{body}</svg>");
        let fonts = std::sync::Arc::clone(&fonts);
        let faces = on_small_stack(move || {
            let limits = Limits { depth: 200_000, nodes: 400_000, ..Limits::DEFAULT };
            let opts = sumie::ParseOptions { limits, ..sumie::ParseOptions::DEFAULT };
            let res = sumie::Resources::with_fonts(&fonts);
            let d = sumie::parse(src.as_bytes(), &opts, &sumie::Never).unwrap();
            d.estimate_build(&res, &sumie::Never)?;
            d.build(&res, &sumie::Never).map(|t| t.report().fonts().len())
        });
        match faces {
            Ok(n) => built += n,
            Err(e) => assert!(matches!(e, sumie::Error::Unsupported(_)), "{e:?}"),
        }
    }
    assert!(built + 2 >= all, "{built} {all}");
}

/// 読む段から全体を描くまでを 128 KiB のスタックで通し、各段の結果と描いた画素に色が付いたか（不透明の画素の数）を返す。
fn render_small(src: String, limits: Limits) -> Result<usize, sumie::Error> {
    let opts = sumie::ParseOptions { limits, ..sumie::ParseOptions::DEFAULT };
    on_small_stack(move || {
        sumie::estimate_parse(src.as_bytes(), &opts, &sumie::Never)?;
        let d = sumie::parse(src.as_bytes(), &opts, &sumie::Never)?;
        d.estimate_build(&sumie::Resources::NONE, &sumie::Never)?;
        let t = d.build(&sumie::Resources::NONE, &sumie::Never)?;
        draw_all_and_half(&t)
    })
}

/// 全体と左の半分を描き、全体の不透明の画素の数を返す（1 つの関数の積み上げの枠を小さく保つため分ける）。
fn draw_all_and_half(t: &sumie::Tree) -> Result<usize, sumie::Error> {
    let plan = t.plan(&sumie::RenderOptions::DEFAULT, &sumie::Never)?;
    let size = plan.pixel_size();
    let mut px = vec![0u8; size.width as usize * size.height as usize * 4];
    let mut out = sumie::PixmapMut::new(&mut px, size.width, size.height, size.width as usize * 4)?;
    plan.render(&mut out, &sumie::Never)?;
    let half = sumie::PixelRect { x: 0, y: 0, width: size.width / 2, height: size.height };
    let mut part = vec![0u8; half.width as usize * half.height as usize * 4];
    let mut out = sumie::PixmapMut::new(&mut part, half.width, half.height, half.width as usize * 4)?;
    plan.render_region(half, &mut out, &sumie::Never)?;
    Ok(px.as_chunks::<4>().0.iter().filter(|p| p[3] == 255).count())
}

/// 描く段の例（M2）：太い破線の長いパス（2 次曲線・弧・round の継ぎ目と端）と、1 万段の入れ子の g の中の破線の角の丸い
/// 矩形を、128 KiB のスタックで最後まで描く（平坦化・線の外形・破線・ラスタライズ・範囲の描画は再帰しない。単位 4 の
/// レビュー）。
#[test]
fn strokes_and_dashes_on_a_small_stack() {
    let x = "xmlns=\"http://www.w3.org/2000/svg\" width=\"64\" height=\"64\"";
    // 行って戻る曲線と弧（5000 組）を少しずつ下へずらす
    let mut d = String::from("M20 5");
    for i in 0..5000 {
        let s = if i % 2 == 0 { 1 } else { -1 };
        d.push_str(&format!(" q 10 {} 20 0 a 12 8 {} 0 1 -20 0.01", 6 * s, i % 90));
    }
    let path = format!(
        "<svg {x}><path d=\"{d}\" fill=\"none\" stroke=\"black\" stroke-width=\"3\" stroke-dasharray=\"1 0.5\" \
         stroke-linejoin=\"round\" stroke-linecap=\"round\"/></svg>"
    );
    let n = 10_000;
    let nested = format!(
        "<svg {x}>{}<rect x=\"2\" y=\"2\" width=\"40\" height=\"30\" rx=\"5\" fill=\"green\" stroke=\"navy\" \
         stroke-width=\"2\" stroke-dasharray=\"3 1\" stroke-linejoin=\"miter-clip\"/>{}</svg>",
        "<g transform=\"rotate(0.001)\" stroke-dashoffset=\"1\">".repeat(n),
        "</g>".repeat(n)
    );
    let deep = Limits { depth: 20_000, ..Limits::DEFAULT };
    for (name, src) in [("破線の長いパス", path), ("入れ子の中の破線の矩形", nested)] {
        let painted = render_small(src, deep).unwrap_or_else(|e| panic!("{name}：{e:?}"));
        assert!(painted > 50, "{name}：描いた不透明の画素が {painted}");
    }
}

/// feImage の参照先の型紙（M4 の単位 C2・E1c）：1000 段近い入れ子の g の外と中ほどを feImage が指し、参照先をもう 1 度見る段と、
/// 参照先を filter の中身のあとに層として並べて描く段を 128 KiB のスタックで通す（歩きは再帰しない）。
#[test]
fn feimage_targets_on_a_small_stack() {
    let n = 1000;
    let mut src = String::from(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"4\" height=\"4\"><filter id=\"f\" x=\"0\" y=\"0\" width=\"1\" height=\"1\">\
         <feImage href=\"#t0\"/><feImage href=\"#t500\"/><feImage href=\"#t990\"/></filter><defs>",
    );
    for i in 0..n {
        src.push_str(&format!("<g id=\"t{i}\">"));
    }
    src.push_str("<rect width=\"1\" height=\"1\"/>");
    src.push_str(&"</g>".repeat(n));
    src.push_str("</defs><rect width=\"4\" height=\"4\" filter=\"url(#f)\"/></svg>");
    // ファズの上限（木を作る段の手間 2^24）の内で作る（feImage の層は単位 E1c から描く）
    let d = sumie::parse(src.as_bytes(), &sumie::ParseOptions::DEFAULT, &sumie::Never).unwrap();
    let e = d.estimate_build(&sumie::Resources::NONE, &sumie::Never).unwrap();
    assert!(e.work < 1 << 24, "{e:?}");
    assert!(d.build(&sumie::Resources::NONE, &sumie::Never).is_ok());
    let bytes = src.clone();
    let out = on_small_stack(move || sumie::fuzzing::build_ops(bytes.as_bytes()));
    assert_eq!(out.check, Check::Ok, "{out:?}");
    assert!(out.reached, "{out:?}");
    // 3 つの層（最後の feImage の結果が残る：参照先の 1 × 1 の矩形。領域の原点が 0 なのでずれない）を全体と範囲で描く
    let painted = render_small(src, Limits::DEFAULT).unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(painted, 1);
}

/// filter の層（M4 の単位 D2）：300 段の入れ子の filter の群（feOffset と feMerge とぼかし、CSS の blur()）を 128 KiB の
/// スタックで最後まで描く（要る範囲・区域・区画の求め方は再帰しない）。
#[test]
fn nested_filters_on_a_small_stack() {
    let n = 300;
    let mut src = String::from(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"48\" height=\"48\"><filter id=\"f\" x=\"-1\" y=\"-1\" \
         width=\"3\" height=\"3\"><feOffset dx=\".1\" result=\"a\"/><feGaussianBlur stdDeviation=\".3\" result=\"b\"/>\
         <feMerge><feMergeNode in=\"a\"/><feMergeNode in=\"b\"/></feMerge></filter>",
    );
    for i in 0..n {
        src.push_str(if i % 2 == 0 { "<g filter=\"url(#f)\">" } else { "<g style=\"filter: blur(.2px)\">" });
    }
    src.push_str("<rect x=\"8\" y=\"8\" width=\"30\" height=\"30\" fill=\"green\"/>");
    src.push_str(&"</g>".repeat(n));
    src.push_str("</svg>");
    let painted = render_small(src, Limits { depth: 2_000, ..Limits::DEFAULT }).unwrap();
    assert!(painted > 50, "描いた不透明の画素が {painted}");
}

/// 局所の面（M4 の単位 D2b）：200 段の入れ子の、回した filter の群（90° の回転・斜め・格子の面を交互に積む）を 128 KiB の
/// スタックで最後まで描く（枠の積み上げは再帰しない。D2b1 の 1 回目のレビュー）。回す角は 90°（外接の箱が育たない）：3° の
/// 回転は段ごとに外接の箱が (cos + sin) 倍に育ち、回転のない群と交互に入れ子にすると回転 96 回から描く手間の上限で断る
/// （安全に。Limit。80 回までは描く。ADR-206 (2)(g)）。
#[test]
fn nested_rotated_filters_on_a_small_stack() {
    let n = 200;
    let mut src = String::from(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"48\" height=\"48\"><filter id=\"f\" x=\"-1\" y=\"-1\" \
         width=\"3\" height=\"3\"><feOffset dx=\".1\" result=\"a\"/><feGaussianBlur stdDeviation=\".3 .1\" result=\"b\"/>\
         <feMerge><feMergeNode in=\"a\"/><feMergeNode in=\"b\"/></feMerge></filter>",
    );
    for i in 0..n {
        src.push_str(match i % 4 {
            0 | 2 => "<g transform=\"rotate(90 24 24)\" filter=\"url(#f)\">",
            1 => "<g transform=\"skewX(1)\" style=\"filter: blur(.2px)\">",
            _ => "<g transform=\"scale(1 .99)\" style=\"filter: blur(.2px)\">",
        });
    }
    src.push_str("<rect x=\"8\" y=\"8\" width=\"30\" height=\"30\" fill=\"green\"/>");
    src.push_str(&"</g>".repeat(n));
    src.push_str("</svg>");
    let painted = render_small(src, Limits { depth: 2_000, ..Limits::DEFAULT }).unwrap();
    assert!(painted > 50, "描いた不透明の画素が {painted}");
}

/// pattern のタイルと marker の中身の filter（M4 の単位 D2b2）：pattern の中身と marker の中身に 150 段ずつの入れ子の filter
/// の群（回した局所の面と格子の面を交互に）を置き、回した filter の群の中の marker で描くものを、128 KiB のスタックで最後まで
/// 描く（型紙の中の filter の層の枠は marker の歩きの段に書き戻し、再帰しない）。
#[test]
fn filters_in_tiles_and_markers_on_a_small_stack() {
    let n = 150;
    let nest = |inner: &str| {
        let mut s = String::new();
        for i in 0..n {
            s.push_str(if i % 2 == 0 {
                "<g transform=\"rotate(90 10 10)\" filter=\"url(#f)\">"
            } else {
                "<g style=\"filter: blur(.2px)\">"
            });
        }
        s.push_str(inner);
        s.push_str(&"</g>".repeat(n));
        s
    };
    let src = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"48\" height=\"48\"><filter id=\"f\" x=\"-1\" y=\"-1\" \
         width=\"3\" height=\"3\"><feOffset dx=\".1\" result=\"a\"/><feGaussianBlur stdDeviation=\".3 .1\" result=\"b\"/>\
         <feMerge><feMergeNode in=\"a\"/><feMergeNode in=\"b\"/></feMerge></filter>\
         <pattern id=\"p\" width=\"20\" height=\"20\" patternUnits=\"userSpaceOnUse\">{}</pattern>\
         <marker id=\"m\" markerWidth=\"20\" markerHeight=\"20\" refX=\"10\" refY=\"10\" markerUnits=\"userSpaceOnUse\">{}</marker>\
         <rect width=\"48\" height=\"24\" fill=\"url(#p)\"/>\
         <g transform=\"rotate(90 24 24)\" filter=\"url(#f)\"><path d=\"M12 30 L36 40\" stroke=\"none\" marker-start=\"url(#m)\" \
         marker-end=\"url(#m)\"/></g></svg>",
        nest("<rect x=\"4\" y=\"4\" width=\"12\" height=\"12\" fill=\"green\"/>"),
        nest("<rect x=\"4\" y=\"4\" width=\"12\" height=\"12\" fill=\"blue\"/>"),
    );
    let painted = render_small(src, Limits { depth: 2_000, ..Limits::DEFAULT }).unwrap();
    // pattern（48 × 24 の帯に 12 × 12 の中身が 2.4 × 1.2 枚）と、marker 2 つ
    assert!(painted > 400, "描いた不透明の画素が {painted}");
}
