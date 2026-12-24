#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing
)]

use super::*;
use crate::budget::Budget;
use crate::cancel::Never;
use crate::error::{Error, Feature, InvalidReason, Resource, Stage};
use crate::fuzzing::{Check, xml_parse_with};

const SVG: &str = "xmlns=\"http://www.w3.org/2000/svg\"";

/// 数える段と作る段を通し、見積もりの約束と鎖を確かめてから、読んだ文書を返す。
fn parse_with(src: &[u8], limits: &Limits) -> Result<(XmlDoc, XmlCounts), Error> {
    let o = xml_parse_with(src, limits);
    assert_eq!(o.check, Check::Ok, "{o:?}");
    assert!(o.build_work <= o.build_estimate && o.build_peak <= o.build_peak_estimate, "{o:?}");
    let eb = Budget::new(Stage::Parse, limits.parse_work, limits.parse_bytes, &Never);
    let counts = count(src, limits, &eb, Stage::Parse)?;
    let b = Budget::new(Stage::Parse, counts.build_work(), counts.build_peak(), &Never);
    let doc = build(src, &counts, limits, &b, Stage::Parse)?;
    // 結果の量は数えた結果の量と同じ
    assert_eq!(doc.bytes(), counts.result_bytes());
    Ok((doc, counts))
}

fn parse(src: &str) -> Result<XmlDoc, Error> {
    parse_with(src.as_bytes(), &Limits::DEFAULT).map(|(d, _)| d)
}

fn reason(r: Result<XmlDoc, Error>) -> Option<InvalidReason> {
    match r {
        Err(Error::Invalid(i)) => Some(i.reason),
        _ => None,
    }
}

fn feature(r: Result<XmlDoc, Error>) -> Option<Feature> {
    match r {
        Err(Error::Unsupported(u)) => Some(u.feature),
        _ => None,
    }
}

/// 要素の局所名の並び（行きがけの順）。
fn names(doc: &XmlDoc, src: &str) -> Vec<String> {
    doc.nodes
        .as_slice()
        .iter()
        .filter(|n| n.kind == KIND_ELEMENT)
        .map(|n| String::from_utf8_lossy(doc.local(src.as_bytes(), n)).to_string())
        .collect()
}

#[test]
fn nodes_attrs_and_links() {
    let src = format!("<svg {SVG} width=\"10\"><g id=\"a\"><rect/>text<circle r='1'/></g><!-- c --><?pi x?></svg>");
    let doc = parse(&src).unwrap();
    assert_eq!(names(&doc, &src), ["svg", "g", "rect", "circle"]);
    let b = src.as_bytes();
    let root = doc.node(0).unwrap();
    assert_eq!(root.ns, NS_SVG);
    assert_eq!(
        doc.attr(
            b,
            root,
            NS_NONE,
            b"width",
            &crate::budget::Budget::new(crate::error::Stage::Parse, u64::MAX, u64::MAX, &crate::cancel::Never)
        )
        .unwrap(),
        Some(b"10".as_slice())
    );
    // xmlns は属性に入れない
    assert_eq!(doc.attrs_of(root).len(), 1);
    let g = doc.node(root.first_child).unwrap();
    assert_eq!(
        doc.attr(
            b,
            g,
            NS_NONE,
            b"id",
            &crate::budget::Budget::new(crate::error::Stage::Parse, u64::MAX, u64::MAX, &crate::cancel::Never)
        )
        .unwrap(),
        Some(b"a".as_slice())
    );
    let rect = doc.node(g.first_child).unwrap();
    let text = doc.node(rect.next_sibling).unwrap();
    assert_eq!(text.kind, KIND_TEXT);
    assert_eq!(doc.text(b, text), b"text");
    let circle = doc.node(text.next_sibling).unwrap();
    assert_eq!(
        doc.attr(
            b,
            circle,
            NS_NONE,
            b"r",
            &crate::budget::Budget::new(crate::error::Stage::Parse, u64::MAX, u64::MAX, &crate::cancel::Never)
        )
        .unwrap(),
        Some(b"1".as_slice())
    );
    assert_eq!(circle.next_sibling, NONE);
}

#[test]
fn namespaces() {
    let b = |s: &str| parse(s).map(|d| d.nodes.as_slice().iter().map(xml_ns).collect::<Vec<_>>());
    // 接頭辞つきの SVG・既定の名前空間の入れ子・XLink
    let src = "<s:svg xmlns:s=\"http://www.w3.org/2000/svg\"><s:rect/><x xmlns=\"urn:x\"><y/></x></s:svg>";
    assert_eq!(b(src).unwrap(), [NS_SVG, NS_SVG, NS_OTHER, NS_OTHER]);
    let src =
        format!("<svg {SVG} xmlns:xlink=\"http://www.w3.org/1999/xlink\"><use xlink:href=\"#a\" href=\"#b\"/></svg>");
    let doc = parse(&src).unwrap();
    let u = doc.node(1).unwrap();
    assert_eq!(
        doc.attr(
            src.as_bytes(),
            u,
            NS_XLINK,
            b"href",
            &crate::budget::Budget::new(crate::error::Stage::Parse, u64::MAX, u64::MAX, &crate::cancel::Never)
        )
        .unwrap(),
        Some(b"#a".as_slice())
    );
    assert_eq!(
        doc.attr(
            src.as_bytes(),
            u,
            NS_NONE,
            b"href",
            &crate::budget::Budget::new(crate::error::Stage::Parse, u64::MAX, u64::MAX, &crate::cancel::Never)
        )
        .unwrap(),
        Some(b"#b".as_slice())
    );
    // 名前空間のない文書・xml の接頭辞
    assert_eq!(b("<svg><rect xml:space=\"preserve\"/></svg>").unwrap(), [NS_NONE, NS_NONE]);
    // 束ねていない接頭辞・xmlns の誤用
    assert_eq!(reason(parse("<a:svg/>")), Some(InvalidReason::Xml));
    assert_eq!(reason(parse("<svg b:x=\"1\"/>")), Some(InvalidReason::Xml));
    assert_eq!(reason(parse("<svg xmlns:xml=\"urn:x\"/>")), Some(InvalidReason::Xml));
    for bad in [
        "<svg xmlns:a=\"http://www.w3.org/XML/1998/namespace\"/>",
        "<svg xmlns=\"http://www.w3.org/XML/1998/namespace\"/>",
        "<svg xmlns:a=\"http://www.w3.org/2000/xmlns/\"/>",
        // `xmlns:xmlns` は受けるが束ねない（使えば束ねていない接頭辞）
        "<svg xmlns:xmlns=\"urn:a\"><xmlns:g/></svg>",
        "<svg xmlns:p=\"urn:a\" xmlns:p=\"urn:a\"/>",
        "<svg xmlns:=\"urn:a\"/>",
    ] {
        assert_eq!(reason(parse(bad)), Some(InvalidReason::Xml), "{bad}");
    }
    assert_eq!(b("<svg xmlns:xml=\"http://www.w3.org/XML/1998/namespace\"/>").unwrap(), [NS_NONE]);
    assert_eq!(b("<svg xmlns:xmlns=\"urn:a\"/>").unwrap(), [NS_NONE]);
    // 既定の名前空間を空にして取り消す
    assert_eq!(
        b(&format!("<svg {SVG}><g xmlns=\"\"><rect/></g><rect/></svg>")).unwrap(),
        [NS_SVG, NS_NONE, NS_NONE, NS_SVG]
    );
    // 空の URI に束ねた接頭辞は「そのほか」（roxmltree と同じ。名前空間のない属性とは重ならない）
    let src = "<svg xmlns:p=\"\" p:a=\"1\" a=\"2\"><p:x/></svg>";
    let doc = parse(src).unwrap();
    assert_eq!(doc.nodes.as_slice().iter().map(xml_ns).collect::<Vec<_>>(), [NS_NONE, NS_OTHER]);
    assert_eq!(doc.attrs_of(doc.node(0).unwrap()).iter().map(|a| a.ns).collect::<Vec<_>>(), [NS_OTHER, NS_NONE]);
    // 既定の名前空間の宣言の重なりは最初のもの
    assert_eq!(b(&format!("<svg {SVG} xmlns=\"urn:a\"><g/></svg>")).unwrap(), [NS_SVG, NS_SVG]);
    assert_eq!(b(&format!("<svg xmlns=\"urn:a\" {SVG}/>")).unwrap(), [NS_OTHER]);
    // 頭の `:` だけの名前は接頭辞のない名前
    let src = format!("<:svg {SVG}><rect :width=\"1\"/></:svg>");
    let doc = parse(&src).unwrap();
    assert_eq!(names(&doc, &src), ["svg", "rect"]);
    assert_eq!(
        doc.attr(
            src.as_bytes(),
            doc.node(1).unwrap(),
            NS_NONE,
            b"width",
            &crate::budget::Budget::new(crate::error::Stage::Parse, u64::MAX, u64::MAX, &crate::cancel::Never)
        )
        .unwrap(),
        Some(b"1".as_slice())
    );
    assert_eq!(reason(parse("<svg :a=\"1\" a=\"2\"/>")), Some(InvalidReason::Xml));
    // 閉じのタグも接頭辞と局所名で比べる・`:xmlns` は既定の名前空間の宣言
    for good in ["<svg></:svg>", "<:svg></svg>", "<:svg></:svg>"] {
        assert!(parse(good).is_ok(), "{good}");
    }
    assert_eq!(b("<svg :xmlns=\"http://www.w3.org/2000/svg\"/>").unwrap(), [NS_SVG]);
    for bad in ["<a:svg xmlns:a=\"urn:a\"></:svg>", "<svg></::svg>", "<svg></svg:>"] {
        assert_eq!(reason(parse(bad)), Some(InvalidReason::Xml), "{bad}");
    }
    for bad in ["<a:/>", "<:/>", "<::a/>", "<a:b:c/>", "<svg a:=\"1\"/>", "<svg ::a=\"1\"/>", "<svg a:b:c=\"1\"/>"] {
        assert_eq!(reason(parse(bad)), Some(InvalidReason::Xml), "{bad}");
    }
    // 名前空間の束ねは要素の中だけ
    assert_eq!(reason(parse("<svg><g xmlns:p=\"urn:p\"/><p:x/></svg>")), Some(InvalidReason::Xml));
    // 実体で書いた名前空間（Illustrator の書き方）
    let ai = "<!DOCTYPE svg PUBLIC \"-//W3C//DTD SVG 1.1//EN\" \"http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd\" [<!ENTITY ns_svg \"http://www.w3.org/2000/svg\">]><svg xmlns=\"&ns_svg;\"/>";
    assert_eq!(b(ai).unwrap(), [NS_SVG]);
}

#[test]
fn entities_and_references() {
    let src = format!(
        "<!DOCTYPE svg [<!ENTITY c \"#ff0000\"><!ENTITY c \"blue\">]><svg {SVG} fill=\"&c;\">&lt;&#65;&#x42;&c;</svg>"
    );
    let doc = parse(&src).unwrap();
    let b = src.as_bytes();
    let svg = doc.node(0).unwrap();
    // 同じ名前は最初の宣言
    assert_eq!(
        doc.attr(
            b,
            svg,
            NS_NONE,
            b"fill",
            &crate::budget::Budget::new(crate::error::Stage::Parse, u64::MAX, u64::MAX, &crate::cancel::Never)
        )
        .unwrap(),
        Some(b"#ff0000".as_slice())
    );
    assert_eq!(doc.text(b, doc.node(svg.first_child).unwrap()), b"<AB#ff0000");
    // 知らない実体・壊れた文字の参照・文書の文字でない参照
    assert_eq!(reason(parse(&format!("<svg {SVG}>&nope;</svg>"))), Some(InvalidReason::Xml));
    assert_eq!(reason(parse(&format!("<svg {SVG}>&#xZZ;</svg>"))), Some(InvalidReason::Xml));
    assert_eq!(reason(parse(&format!("<svg {SVG}>&#0;</svg>"))), Some(InvalidReason::Xml));
    assert_eq!(reason(parse(&format!("<svg {SVG}>&amp</svg>"))), Some(InvalidReason::Xml));
}

#[test]
fn dtd_unsupported_like_kura() {
    let s = |d: &str| format!("<!DOCTYPE svg [{d}]><svg {SVG}/>");
    assert_eq!(feature(parse(&s("<!ENTITY % p \"x\">"))), Some(Feature::ParameterEntity));
    assert_eq!(feature(parse(&s("%p;"))), Some(Feature::ParameterEntity));
    assert_eq!(feature(parse(&s("<!ENTITY e SYSTEM \"file:///etc/hosts\">"))), Some(Feature::ExternalEntity));
    for v in ["<g/>", "&amp;", "%p;"] {
        assert_eq!(feature(parse(&s(&format!("<!ENTITY e \"{v}\">")))), Some(Feature::MarkupEntity), "{v}");
    }
    // ELEMENT・注釈・処理命令は読み飛ばし、ATTLIST の既定の値は当てる（ADR-66。引用の中の `>`・`]` も読める）
    let ok = s("<!ELEMENT svg ANY><!ATTLIST svg fill CDATA \"green\" x CDATA '>]'><!-- ] --><?pi ]?>");
    let doc = parse(&ok).unwrap();
    let names: Vec<&[u8]> = doc.attrs_of(doc.node(0).unwrap()).iter().map(|a| a.local.of(ok.as_bytes())).collect();
    assert_eq!(names, [b"fill".as_slice(), b"x"]);
}

#[test]
fn normalization() {
    let src = format!("<svg {SVG} a=\"x\ty\r\nz\nw\" b=\"&#10;\">a\r\nb\rc<![CDATA[d\r\ne]]></svg>");
    let doc = parse(&src).unwrap();
    let b = src.as_bytes();
    let svg = doc.node(0).unwrap();
    assert_eq!(
        doc.attr(
            b,
            svg,
            NS_NONE,
            b"a",
            &crate::budget::Budget::new(crate::error::Stage::Parse, u64::MAX, u64::MAX, &crate::cancel::Never)
        )
        .unwrap(),
        Some(b"x y z w".as_slice())
    );
    // 文字の参照の改行は揃えない
    assert_eq!(
        doc.attr(
            b,
            svg,
            NS_NONE,
            b"b",
            &crate::budget::Budget::new(crate::error::Stage::Parse, u64::MAX, u64::MAX, &crate::cancel::Never)
        )
        .unwrap(),
        Some(b"\n".as_slice())
    );
    let t = doc.node(svg.first_child).unwrap();
    assert_eq!(doc.text(b, t), b"a\nb\nc");
    let cd = doc.node(t.next_sibling).unwrap();
    assert_eq!(doc.text(b, cd), b"d\ne");
    assert!(cd.flags & FLAG_CDATA != 0);
    // 展開しない値は入力を借りる
    let plain = format!("<svg {SVG} a=\"plain\">t</svg>");
    let (doc, counts) = parse_with(plain.as_bytes(), &Limits::DEFAULT).unwrap();
    assert_eq!(counts.store, 0);
    assert_eq!(doc.attrs_of(doc.node(0).unwrap())[0].flags & FLAG_IN_STORE, 0);
}

#[test]
fn xml_space_is_inherited() {
    let src = format!("<svg {SVG} xml:space=\"preserve\"><g><t>x</t></g><g xml:space=\"default\"><t>y</t></g></svg>");
    let doc = parse(&src).unwrap();
    let pres: Vec<bool> = doc.nodes.as_slice().iter().map(|n| n.flags & FLAG_PRESERVE != 0).collect();
    assert_eq!(pres, [true, true, true, true, false, false, false]);
    // 揃えたあとの値で見る（文字の参照・実体）・知らない値は無いものとして親から受け継ぐ
    let src = format!(
        "<!DOCTYPE svg [<!ENTITY p \"preserve\">]><svg {SVG}><g xml:space=\"&#x70;reserve\"><t/></g><g xml:space=\"&p;\"/><g xml:space=\"preserve\"><g xml:space=\"Preserve\"/></g></svg>"
    );
    let doc = parse(&src).unwrap();
    let pres: Vec<bool> = doc.nodes.as_slice().iter().map(|n| n.flags & FLAG_PRESERVE != 0).collect();
    assert_eq!(pres, [false, true, true, true, true, true]);
}

#[test]
fn well_formedness() {
    for bad in [
        "<svg><g></svg>",
        "<svg>",
        "<svg/>x",
        "<svg/><svg/>",
        "<svg a=\"<\"/>",
        "<svg a=\"1\"b=\"2\"/>",
        "<svg a=\"1\" a=\"2\"/>",
        "<svg xmlns:p=\"urn:p\" p:a=\"1\" p:a=\"2\"/>",
        "<svg><!-- a -- b --></svg>",
        "<svg>]]></svg>",
        "<svg><1/></svg>",
        "<svg/><?xml version=\"1.0\"?>",
        " <?xml version=\"1.0\"?><svg/>",
        "<svg a=1/>",
        "<svg>\u{1}</svg>",
        "<svg><!DOCTYPE x></svg>",
        "<!DOCTYPE a><!DOCTYPE b><svg/>",
        "x<svg/>",
        "",
        "<svg></svg >trailing",
        // XML の宣言（文書の頭だけ・形は XMLDecl）
        "<?xml version=\"1.0\"?><?xml version=\"1.0\"?><svg/>",
        "<svg><?xml x?></svg>",
        "<?xml version=\"1.0\" foo=\"bar\"?><svg/>",
        "<?xml encoding=\"UTF-8\"?><svg/>",
        "<?xml ?><svg/>",
        "<?xml version=\"1.0\"encoding=\"UTF-8\"?><svg/>",
        "<?xml version=\"1.0\" standalone=\"no\" encoding=\"UTF-8\"?><svg/>",
        "<?xml version=1.0?><svg/>",
        "<?xml\u{1}?><svg/>",
        "<?xml version=\"1.0\"?>",
        // 文字の参照
        "<svg>&#xFFFE;</svg>",
        "<svg>&#0;</svg>",
        "<svg>&#x1F;</svg>",
        "<svg>&#x100000000;</svg>",
        "<svg>&#4294967296;</svg>",
        "<svg>&#+65;</svg>",
        "<svg>&#X41;</svg>",
        "<svg>&#x;</svg>",
        "<svg a=\"&#xFFFF;\"/>",
        // DTD
        "<!DOCTYPE svg [ x ]><svg/>",
        "<!DOCTYPE svg [<!FOO bar>]><svg/>",
        "<!DOCTYPE svg [<!ENTITYe \"a\">]><svg/>",
        "<!DOCTYPE svg [<!ENTITY e\"a\">]><svg/>",
        "<!DOCTYPE svg [<!ENTITY e \"a\" x>]><svg/>",
        "<!DOCTYPE svg [<!ENTITY e \"a\"]><svg/>",
        "<!DOCTYPE svg [<!-- \u{1} -->]><svg/>",
        "<!DOCTYPE svg [<?pi \u{1}?>]><svg/>",
        "<!DOCTYPE svg [<?xml x?>]><svg/>",
        "<!DOCTYPE svg PUBLIC \"a\"><svg/>",
        "<!DOCTYPE svg SYSTEM><svg/>",
        "<!DOCTYPE svg [<!ENTITY e \"a\u{1}b\">]><svg>&e;</svg>",
        "<!DOCTYPE svg [<!ENTITY e \"a\u{FFFE}b\">]><svg>&e;</svg>",
        // 実体の値の `]]>` を文字の中で展開する（roxmltree と同じに誤り）
        "<!DOCTYPE svg [<!ENTITY e \"a]]>b\">]><svg>&e;</svg>",
        "<svg><?xml x?></svg>",
        "<!DOCTYPE svg [<?xml x?>]><svg/>",
    ] {
        assert_eq!(reason(parse(bad)), Some(InvalidReason::Xml), "{bad:?}");
    }
    for good in [
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"no\"?>\n<!-- c --><svg/>\n<!-- after -->",
        "<svg></svg >",
        "<svg a = '1' />",
        "\u{feff}<svg/>",
        "<!DOCTYPE svg><svg/>",
        "<svg><![CDATA[<>&]]></svg>",
        "<svg>a > b</svg>",
        // XML の宣言：頭で空白が続かなければ `?>` まで飛ばす。値は何でも受ける（roxmltree と同じ）
        "<?xml?><svg/>",
        "<?xml$version=\"1.0\"?><svg/>",
        "<?xmlfoo?><svg/>",
        "<?xml-stylesheet href=\"a\"?><svg/>",
        "<?xml version='2.0'?><svg/>",
        "<?xml version = \"1.0\" ?><svg/>",
        "<?xml\tversion=\"1.0\"?><svg/>",
        "<?xml version=\"1.0\" encoding=\"latin1\" standalone=\"maybe\"?><svg/>",
        "\u{feff}<?xml version=\"1.0\"?><svg/>",
        "<svg><?XML x?><?xml-stylesheet a?></svg>",
        // `<?xml` に #x20 が続かなければ、どこでも処理命令（roxmltree と同じ）
        "<svg><?xml?></svg>",
        "<svg><?xml\tx?></svg>",
        "<svg><?xml\nx?></svg>",
        "<svg/><?xml?>",
        "<!DOCTYPE svg [<?xml?>]><svg/>",
        "<!DOCTYPE svg [<?xml\tx?>]><svg/>",
        "<?xml\n version=\"1.0\"\n standalone=\"no\" encoding=\"UTF-8\"?><svg/>",
        "\u{feff}<?xml\tfoo?><svg/>",
        "<?xml version=\"1.0\"?><?xml\tx?><svg/>",
        // 実体の値の `]]>` は属性の中なら受ける
        "<!DOCTYPE svg [<!ENTITY e \"a]]>b\">]><svg a=\"&e;\"/>",
        // DTD の宣言の中の文字は確かめない・実体の値の文字は属性の中では確かめない（roxmltree と同じ）
        "<!DOCTYPE svg [<!ATTLIST svg x CDATA \"1\u{1}\">]><svg/>",
        "<!DOCTYPE svg SYSTEM \"a\u{1}\"><svg/>",
        "<!DOCTYPE svg [<!ENTITY e \"a\u{1}b\">]><svg a=\"&e;\"/>",
        "<!DOCTYPE svg [<!ENTITY e \"a\u{1}b\">]><svg/>",
        "<!DOCTYPE svg [<!ELEMENTsvg ANY>]><svg/>",
        "<!DOCTYPE svg [<!NOTATION n SYSTEM \"x\">]><svg/>",
        "<!DOCTYPE svg [ ] ><svg/>",
        "<!DOCTYPE svg [<!ENTITY  e   \"a\" >]><svg>&e;</svg>",
        "<!DOCTYPE svg PUBLIC \"a\" \"b\"><svg/>",
    ] {
        assert!(parse(good).is_ok(), "{good:?}");
    }
    // 文字の参照：サロゲートと U+10FFFF を超える値は U+FFFD
    for (src, want) in [
        ("<svg>&#xD800;</svg>", "\u{FFFD}"),
        ("<svg>&#55296;</svg>", "\u{FFFD}"),
        ("<svg>&#x110000;</svg>", "\u{FFFD}"),
        ("<svg>&#xFFFFFFFF;</svg>", "\u{FFFD}"),
        ("<svg>&#4294967295;</svg>", "\u{FFFD}"),
        ("<svg>&#x10FFFF;</svg>", "\u{10FFFF}"),
        ("<svg>&#x000000000000000000041;</svg>", "A"),
    ] {
        let doc = parse(src).unwrap();
        assert_eq!(doc.text(src.as_bytes(), doc.node(1).unwrap()), want.as_bytes(), "{src}");
    }
}

#[test]
fn encodings() {
    assert_eq!(feature(parse_with(&[0x1f, 0x8b, 8, 0], &Limits::DEFAULT).map(|x| x.0)), Some(Feature::Svgz));
    assert_eq!(feature(parse_with(&[0xFF, 0xFE, b'<', 0], &Limits::DEFAULT).map(|x| x.0)), Some(Feature::Encoding));
    let latin = b"<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?><svg>\xe9</svg>";
    assert_eq!(feature(parse_with(latin, &Limits::DEFAULT).map(|x| x.0)), Some(Feature::Encoding));
    // ASCII だけなら宣言に依らず読む
    assert!(parse("<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?><svg/>").is_ok());
    let bad = b"<svg>\xe9</svg>";
    assert_eq!(reason(parse_with(bad, &Limits::DEFAULT).map(|x| x.0)), Some(InvalidReason::Utf8));
    // 塊の境目をまたぐ多バイトの文字
    let mut long = String::from("<svg>");
    long.push_str(&"a".repeat(65534));
    long.push_str(&"鞍".repeat(10));
    long.push_str("</svg>");
    assert!(parse(&long).is_ok());
}

#[test]
fn limits_are_kept() {
    let lim = |f: &dyn Fn(&mut Limits)| {
        let mut l = Limits::DEFAULT;
        f(&mut l);
        l
    };
    let deep = format!("{}{}", "<g>".repeat(2000), "</g>".repeat(2000));
    match parse_with(deep.as_bytes(), &Limits::DEFAULT) {
        Err(Error::Limit(l)) => assert_eq!(l.resource, Resource::Depth),
        r => panic!("{:?}", r.map(|_| ())),
    }
    let many = format!("<svg>{}</svg>", "<g/>".repeat(100));
    match parse_with(many.as_bytes(), &lim(&|l| l.nodes = 50)) {
        Err(Error::Limit(l)) => assert_eq!(l.resource, Resource::Nodes),
        r => panic!("{:?}", r.map(|_| ())),
    }
    match parse_with(many.as_bytes(), &lim(&|l| l.input_bytes = 10)) {
        Err(Error::Limit(l)) => assert_eq!(l.resource, Resource::Input),
        r => panic!("{:?}", r.map(|_| ())),
    }
}

/// Kura の `svg.rs` の試験の攻撃の例（実体の爆弾・DTD のまわりの多バイト文字）。
#[test]
fn kura_attacks() {
    // 実体の爆弾：64 KiB の値を 1,100 回参照（展開すると 64 MiB を超える）。展開せずに数えて断る
    let a = "x".repeat(1 << 16);
    let r = "&a;".repeat(1100);
    let bomb = format!("<?xml version=\"1.0\"?><!DOCTYPE svg [<!ENTITY a \"{a}\">]><svg {SVG}><desc>{r}</desc></svg>");
    match parse_with(bomb.as_bytes(), &Limits::DEFAULT) {
        Err(Error::Limit(l)) => assert_eq!(l.resource, Resource::Expanded),
        r => panic!("{:?}", r.map(|_| ())),
    }
    // 入れ子の実体（値に参照）は断る
    let nested = format!("<!DOCTYPE svg [<!ENTITY a \"x\"><!ENTITY b \"&a;&a;\">]><svg {SVG}><desc>&b;</desc></svg>");
    assert_eq!(feature(parse(&nested)), Some(Feature::MarkupEntity));
    // 注釈の中の偽の DOCTYPE に惑わされない
    let fake = format!(
        "<?xml version=\"1.0\"?><!-- <!DOCTYPE x []> --><!DOCTYPE svg [<!ENTITY a \"y\">]><svg {SVG}><desc>&a;</desc></svg>"
    );
    assert!(parse(&fake).is_ok());
    // DTD のまわりの多バイト文字
    for (src, ok) in [
        (format!("<?xml version=\"1.0\"?><!DOCTYPE svg [<!ENTITY ns \"鞍\"><!-- 注釈 -->]><svg {SVG}/>"), true),
        (format!("<?xml version=\"1.0\"?><!DOCTYPE svg [<!ENTITY ns \"x\">]>鞍<svg {SVG}/>"), false),
        ("<?xml version=\"1.0\"?><!DOCTYPE svg [<!ENTITY ns \"x\"><circle/></svg>ü鞍".to_string(), false),
        (format!("<?xml version=\"1.0\"?><!DOCTYPE svg [<!ATTLIST svg a CDATA 'あ'> <?pi う?>]><svg {SVG}/>"), true),
        // 宣言の外の文字は誤り（roxmltree と同じ）
        (format!("<?xml version=\"1.0\"?><!DOCTYPE svg [ü鞍 'あ' \"い\" <?pi う?>]><svg {SVG}/>"), false),
    ] {
        let r = parse(&src);
        assert_eq!(r.is_ok(), ok, "{src}: {:?}", r.map(|_| ()));
    }
}

/// 入力のすべての 3 バイトの並び（記号と英数の 15 字）で、どの段も止まらず落ちない（字句がどの枝でも進む）。
#[test]
fn all_three_byte_sequences() {
    let alphabet = b"<>/=\"'&;![]-?a ";
    for &x in alphabet {
        for &y in alphabet {
            for &z in alphabet {
                let o = xml_parse_with(&[x, y, z], &Limits::DEFAULT);
                assert_eq!(o.check, Check::Ok, "{:?}", [x, y, z]);
                let body = [b'<', b's', b'>', x, y, z, b'<', b'/', b's', b'>'];
                let o = xml_parse_with(&body, &Limits::DEFAULT);
                assert_eq!(o.check, Check::Ok, "{:?}", body);
            }
        }
    }
}

/// 長い名前（要素名・接頭辞・実体の名前）でも、1 回の払いが中止を見る間隔を超えない（parse_with が見る）。
#[test]
fn long_names_are_paid_in_chunks() {
    let n = "a".repeat(1_100_000);
    for src in [
        format!("<{n}></{n}>"),
        format!("<svg xmlns:{n}=\"urn:x\"><{n}:g/></svg>"),
        format!("<!DOCTYPE svg [<!ENTITY {n} \"x\">]><svg>&{n};</svg>"),
        // 誤りの道（実体がない）
        format!("<!DOCTYPE svg [<!ENTITY {n}b \"x\">]><svg>&{n};</svg>"),
    ] {
        let o = xml_parse_with(src.as_bytes(), &Limits::DEFAULT);
        assert_eq!(o.check, Check::Ok, "{:?}", o.error);
    }
}

/// 展開の上限は、展開する前に実体ごとに求めた長さで数え、超えた所で断る（読む手間を使い切る前に）。
#[test]
fn expansion_limit_is_checked_before_expanding() {
    let a = "x".repeat(1 << 20);
    for (refs, place) in [(300, "text"), (300, "attr"), (300, "xmlns")] {
        let r = "&a;".repeat(refs);
        let body = match place {
            "text" => format!("<svg {SVG}><desc>{r}</desc></svg>"),
            "attr" => format!("<svg {SVG} a=\"{r}\"/>"),
            _ => format!("<svg xmlns=\"{r}\"/>"),
        };
        let src = format!("<!DOCTYPE svg [<!ENTITY a \"{a}\">]>{body}");
        let o = xml_parse_with(src.as_bytes(), &Limits::DEFAULT);
        assert_eq!(o.check, Check::Ok, "{place}");
        match o.error {
            Some(Error::Limit(l)) => assert_eq!(l.resource, Resource::Expanded, "{place}"),
            e => panic!("{place}: {e:?}"),
        }
        // 前置き・字句・DTD の読み直し・実体の値の 3 回（属性用・文字用・CDATA でない型の形）で入力の約 7 倍。参照ごとには
        // 走査しない（走査すれば 300 × 1 MiB）
        assert!(o.count_work < 8 * (src.len() as u64), "{place}: {}", o.count_work);
    }
    // 上限の内なら読め、xmlns の展開も展開の量に数える
    let small = "x".repeat(100);
    let src = format!("<!DOCTYPE svg [<!ENTITY a \"{small}\">]><svg xmlns=\"{}\"/>", "&a;".repeat(10));
    let (_, counts) = parse_with(src.as_bytes(), &Limits::DEFAULT).unwrap();
    assert!(counts.expanded >= src.len() as u64 + 1000 - 30);
}

/// 属性の中の実体の値の空白（字送り・改行・CRLF）は空白 1 つに揃える。文字の中では CRLF を LF に。
#[test]
fn entity_values_are_normalized() {
    let src = format!("<!DOCTYPE svg [<!ENTITY e \"a\tb\r\nc\nd\re\">]><svg {SVG} a=\"&e;\">&e;</svg>");
    let doc = parse(&src).unwrap();
    let b = src.as_bytes();
    let root = doc.node(0).unwrap();
    assert_eq!(
        doc.attr(
            b,
            root,
            NS_NONE,
            b"a",
            &crate::budget::Budget::new(crate::error::Stage::Parse, u64::MAX, u64::MAX, &crate::cancel::Never)
        )
        .unwrap(),
        Some(b"a b c d e".as_slice())
    );
    assert_eq!(doc.text(b, doc.node(root.first_child).unwrap()), b"a\tb\nc\nd\ne");
}

/// 途中で中止しても、印が立ってから決まった手間の内に止まり、勘定が崩れない。
#[test]
fn cancellation_stops_promptly() {
    use crate::fuzzing::xml_parse_cancel;
    use std::sync::atomic::{AtomicU32, Ordering};
    struct AfterCalls(AtomicU32);
    impl crate::cancel::Cancel for AfterCalls {
        fn cancelled(&self) -> bool {
            self.0.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1)).is_err()
        }
    }
    let a = "x".repeat(1 << 16);
    let srcs = [
        format!("<svg {SVG}>{}</svg>", "<g a=\"1\"/>".repeat(200_000)),
        format!("<!DOCTYPE svg [<!ENTITY a \"{a}\">]><svg {SVG}><desc>{}</desc></svg>", "&a;".repeat(200)),
        format!("<svg {SVG} a=\"{}\"/>", "&amp;".repeat(500_000)),
    ];
    let mut cancelled = 0;
    for src in &srcs {
        for calls in [0u32, 1, 3, 20] {
            let c = AfterCalls(AtomicU32::new(calls));
            let o = xml_parse_cancel(src.as_bytes(), &Limits::DEFAULT, &c);
            assert_eq!(o.check, Check::Ok);
            if o.error == Some(Error::Cancelled) {
                cancelled += 1;
                let work = if o.build_estimate == 0 { o.count_work } else { o.build_work };
                assert!(work < (u64::from(calls) + 2) << 16, "{calls} 回：{work} 単位まで回った");
            }
        }
    }
    assert!(cancelled >= 6, "中止の道を通らなかった（{cancelled}）");
}

/// ATTLIST の既定の値を、書いていない属性に当てる（XML 1.0 §5.1・ADR-66）。CDATA でない型は空白を 1 つに揃える。
#[test]
fn attlist_defaults_are_applied() {
    let attr = |src: &str, node: u32, name: &[u8]| -> Option<Vec<u8>> {
        let doc = parse(src).unwrap();
        doc.attr(
            src.as_bytes(),
            doc.node(node).unwrap(),
            NS_NONE,
            name,
            &crate::budget::Budget::new(crate::error::Stage::Parse, u64::MAX, u64::MAX, &crate::cancel::Never),
        )
        .unwrap()
        .map(<[u8]>::to_vec)
    };
    let d = "<!DOCTYPE svg [<!ENTITY c \"blue\"><!ATTLIST rect fill CDATA \"green\" stroke CDATA \"&c;\" id ID #IMPLIED><!ATTLIST rect fill CDATA \"red\"><!ATTLIST g class NMTOKENS \" x  y \">]>";
    let src = format!("{d}<svg {SVG}><rect/><rect fill=\"black\" id=\"  a   b \"/><g/><g class=\" p\tq \"/></svg>");
    assert_eq!(attr(&src, 1, b"fill").as_deref(), Some(b"green".as_slice()));
    assert_eq!(attr(&src, 1, b"stroke").as_deref(), Some(b"blue".as_slice()));
    assert_eq!(attr(&src, 1, b"id"), None);
    assert_eq!(attr(&src, 2, b"fill").as_deref(), Some(b"black".as_slice()));
    assert_eq!(attr(&src, 2, b"id").as_deref(), Some(b"a b".as_slice()));
    assert_eq!(attr(&src, 3, b"class").as_deref(), Some(b"x y".as_slice()));
    assert_eq!(attr(&src, 4, b"class").as_deref(), Some(b"p q".as_slice()));
    // 名前空間の宣言の既定（古い DTD の書き方）と xml:space の列挙の既定
    let src = "<!DOCTYPE svg [<!ATTLIST svg xmlns CDATA #FIXED \"http://www.w3.org/2000/svg\"><!ATTLIST text xml:space (default|preserve) 'preserve'>]><svg><text/></svg>";
    let doc = parse(src).unwrap();
    assert_eq!(doc.nodes.as_slice().iter().map(xml_ns).collect::<Vec<_>>(), [NS_SVG, NS_SVG]);
    assert_ne!(doc.node(1).unwrap().flags & FLAG_PRESERVE, 0);
    assert_eq!(doc.attrs_of(doc.node(0).unwrap()).len(), 0);
    // 壊れた宣言・壊れた既定の値は当てない（roxmltree は ATTLIST を読まずに受ける。NFR-10）
    for broken in [
        "<!DOCTYPE svg [<!ATTLIST rect fill CDATA \"&nope;\">]><svg><rect/></svg>",
        "<!DOCTYPE svg [<!ATTLIST rect fill CDATA \"a<b\">]><svg><rect/></svg>",
        "<!DOCTYPE svg [<!ATTLIST rect fill CDATA \"&#0;\">]><svg><rect/></svg>",
        "<!DOCTYPE svg [<!ATTLIST rect fill CDAT \"x\">]><svg><rect/></svg>",
    ] {
        assert_eq!(attr(broken, 1, b"fill"), None, "{broken}");
    }
    // 既定の値で足した属性が、書いた属性と同じ URI の別の接頭辞で重なれば、既定の値を捨てる（断らない）
    let src = "<!DOCTYPE svg [<!ATTLIST svg b:x CDATA \"1\">]><svg xmlns:a=\"urn:x\" xmlns:b=\"http://www.w3.org/1999/xlink\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" xlink:x=\"2\"/>";
    let doc = parse(src).unwrap();
    let vals: Vec<&[u8]> = doc.attrs_of(doc.node(0).unwrap()).iter().map(|a| doc.value(src.as_bytes(), a)).collect();
    assert_eq!(vals, [b"2".as_slice()]);
    // 既定の値の展開も展開の上限で数える
    let a = "x".repeat(1 << 20);
    let src = format!(
        "<!DOCTYPE svg [<!ENTITY a \"{a}\"><!ATTLIST g v CDATA \"&a;&a;&a;&a;\">]><svg {SVG}>{}</svg>",
        "<g/>".repeat(40)
    );
    match xml_parse_with(src.as_bytes(), &Limits::DEFAULT).error {
        Some(Error::Limit(l)) => assert_eq!(l.resource, Resource::Expanded),
        e => panic!("{e:?}"),
    }
}

/// 既定の値で足した属性が名前空間の確かめで通らなければ、その属性だけを捨てる（roxmltree は読む。NFR-10）。
/// 壊れた宣言はないものとして、同じ属性のあとの宣言が効く。
#[test]
fn attlist_defaults_never_reject() {
    let names = |src: &str| -> Vec<String> {
        let doc = parse(src).unwrap();
        let b = src.as_bytes();
        doc.attrs_of(doc.node(0).unwrap()).iter().map(|a| String::from_utf8_lossy(a.local.of(b)).to_string()).collect()
    };
    for (decl, want) in [
        ("<!ATTLIST svg foo:bar CDATA \"1\">", vec![]),
        ("<!ATTLIST svg xlink:type CDATA #FIXED \"simple\">", vec![]),
        ("<!ATTLIST svg a:b:c CDATA \"1\">", vec![]),
        ("<!ATTLIST svg xmlns:xml CDATA \"urn:x\">", vec![]),
        ("<!ATTLIST svg xmlns CDATA \"http://www.w3.org/XML/1998/namespace\">", vec![]),
        ("<!ATTLIST svg a CDATA \"&nope;\"><!ATTLIST svg a CDATA \"x\">", vec!["a".to_string()]),
    ] {
        let src = format!("<!DOCTYPE svg [{decl}]><svg/>");
        assert_eq!(names(&src), want, "{decl}");
    }
    let src = "<!DOCTYPE svg [<!ATTLIST svg a CDATA \"&nope;\"><!ATTLIST svg a CDATA \"x\">]><svg/>";
    let doc = parse(src).unwrap();
    assert_eq!(
        doc.attr(
            src.as_bytes(),
            doc.node(0).unwrap(),
            NS_NONE,
            b"a",
            &crate::budget::Budget::new(crate::error::Stage::Parse, u64::MAX, u64::MAX, &crate::cancel::Never)
        )
        .unwrap(),
        Some(b"x".as_slice())
    );
}

/// 既定の値は要素に書かれていないので、値の全部を展開の量に数える（借りる値も）。1 つの大きな既定の値は、当てる要素が
/// なければ断らない。
#[test]
fn attlist_defaults_count_toward_expansion() {
    let big = "x".repeat(1 << 20);
    for tail in ["\t", ""] {
        let src =
            format!("<!DOCTYPE svg [<!ATTLIST g v CDATA \"{big}{tail}\">]><svg {SVG}>{}</svg>", "<g/>".repeat(200));
        match xml_parse_with(src.as_bytes(), &Limits::DEFAULT).error {
            Some(Error::Limit(l)) => assert_eq!(l.resource, Resource::Expanded, "{tail:?}"),
            e => panic!("{tail:?}: {e:?}"),
        }
    }
    let huge = "y".repeat(40 << 20);
    let src = format!("<!DOCTYPE svg [<!ATTLIST g v CDATA \"{huge}\">]><svg {SVG}/>");
    let limits = Limits { input_bytes: 64 << 20, expanded_bytes: 48 << 20, ..Limits::DEFAULT };
    assert!(xml_parse_with(src.as_bytes(), &limits).error.is_none());
    // xml:space の展開は 1 回だけ数える
    let src = format!("<!DOCTYPE svg [<!ENTITY p \"preserve\">]><svg {SVG} xml:space=\"&p;\"/>");
    let (_, counts) = parse_with(src.as_bytes(), &Limits::DEFAULT).unwrap();
    assert_eq!(counts.expanded, src.len() as u64 + 5);
}

/// 長い値・名前を読み直す所（置き場に書く要るか・名前の分け・文字の参照の桁）も払う。
#[test]
fn rescans_are_paid() {
    let v = "a".repeat(1 << 20);
    let src = format!("<svg {SVG} v=\"{v}\"/>");
    let o = xml_parse_with(src.as_bytes(), &Limits::DEFAULT);
    // 前置き・字句・置き場に書く要るかの 3 回
    assert!(o.count_work >= 3 * (1 << 20), "{}", o.count_work);
    let zeros = "0".repeat(1 << 20);
    let src = format!("<svg {SVG}>&#{zeros}65;</svg>");
    let o = xml_parse_with(src.as_bytes(), &Limits::DEFAULT);
    assert!(o.error.is_none());
    assert!(o.count_work >= 3 * (1 << 20), "{}", o.count_work);
}

/// 定義済みの実体の宣言し直しは値を見ずに飛ばす・BOM と UTF-8 でない符号化の宣言は Unsupported。
#[test]
fn predefined_entities_and_declared_encoding() {
    let src = format!("<!DOCTYPE svg [<!ENTITY lt \"&#38;#60;\"><!ENTITY amp \"x\">]><svg {SVG}>&lt;&amp;</svg>");
    let doc = parse(&src).unwrap();
    assert_eq!(doc.text(src.as_bytes(), doc.node(1).unwrap()), b"<&");
    let mut bad = b"\xEF\xBB\xBF<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?><svg>\xE9</svg>".to_vec();
    bad.push(b' ');
    match xml_parse_with(&bad, &Limits::DEFAULT).error {
        Some(Error::Unsupported(u)) => assert_eq!(u.feature, Feature::Encoding),
        e => panic!("{e:?}"),
    }
}

/// CDATA でない型の属性の中の実体も、参照ごとに値を走査しない（DOCTYPE で求めた形を使う）。値は作る段と同じ。
#[test]
fn token_attributes_with_entities() {
    let sp = " ".repeat(1 << 16);
    let src = format!(
        "<!DOCTYPE svg [<!ATTLIST g v NMTOKENS #IMPLIED><!ENTITY e \"{sp}\">]><svg {SVG}><g v=\"{}\"/></svg>",
        "&e;x".repeat(1000)
    );
    let (doc, counts) = parse_with(src.as_bytes(), &Limits::DEFAULT).unwrap();
    let want = vec!["x"; 1000].join(" ");
    assert_eq!(
        doc.attr(
            src.as_bytes(),
            doc.node(1).unwrap(),
            NS_NONE,
            b"v",
            &crate::budget::Budget::new(crate::error::Stage::Parse, u64::MAX, u64::MAX, &crate::cancel::Never)
        )
        .unwrap(),
        Some(want.as_bytes())
    );
    assert!(counts.walk_work < 10 * src.len() as u64, "{}", counts.walk_work);
    // 空白の並びと実体の頭・終わりの空白の組み合わせ
    for (v, want) in [
        (" &e; a &e; ", "b c a b c"),
        ("&e;&e;", "b c b c"),
        ("a&s;b", "a b"),
        ("&s;&s;a&s;", "a"),
        ("a&n;b", "ab"),
        ("&s;", ""),
    ] {
        let src = format!(
            "<!DOCTYPE svg [<!ATTLIST g v NMTOKENS #IMPLIED><!ENTITY e \"  b  c  \"><!ENTITY s \"   \"><!ENTITY n \"\">]><svg {SVG}><g v=\"{v}\"/></svg>"
        );
        let doc = parse(&src).unwrap();
        assert_eq!(
            doc.attr(
                src.as_bytes(),
                doc.node(1).unwrap(),
                NS_NONE,
                b"v",
                &crate::budget::Budget::new(crate::error::Stage::Parse, u64::MAX, u64::MAX, &crate::cancel::Never)
            )
            .unwrap(),
            Some(want.as_bytes()),
            "{v}"
        );
    }
}

/// DTD の宣言は宣言の単位で読む（中の `]`・`<!--`・`<?`・閉じない引用符で、サブセットの終わりを見誤らない。roxmltree と同じに
/// 受ける）。
#[test]
fn dtd_declarations_are_read_as_units() {
    for decl in [
        "<!ELEMENT svg A]NY>",
        "<!NOTATION n]SYSTEM \"x\">",
        "<!ATTLIST svg a CDATA #IMPLIED]>",
        "<!ELEMENT svg<!-- ANY>",
        "<!ATTLIST g b CDATA #IMPLIED<?xml >",
        "<!ELEMENT svg it's>",
        "<!NOTATION n SYSTEM' \"x\">",
    ] {
        let src = format!("<!DOCTYPE svg [{decl}]><svg {SVG}/>");
        assert!(parse(&src).is_ok(), "{decl}");
    }
}

/// 局所名が xmlns で接頭辞を束ねていない属性は既定の名前空間の宣言（roxmltree と同じ）。束ねた接頭辞ならふつうの属性。
/// `xmlns:xml` の重なりは受ける。
#[test]
fn prefixed_xmlns_and_repeated_xml_declarations() {
    let b = |s: &str| parse(s).map(|d| d.nodes.as_slice().iter().map(xml_ns).collect::<Vec<_>>());
    assert_eq!(b("<svg b:xmlns=\"http://www.w3.org/2000/svg\"><rect/></svg>").unwrap(), [NS_SVG, NS_SVG]);
    let src = "<svg xmlns:a=\"urn:a\" a:xmlns=\"http://www.w3.org/2000/svg\"><rect/></svg>";
    let doc = parse(src).unwrap();
    assert_eq!(doc.nodes.as_slice().iter().map(xml_ns).collect::<Vec<_>>(), [NS_NONE, NS_NONE]);
    assert_eq!(doc.attrs_of(doc.node(0).unwrap()).len(), 1);
    let x = "xmlns:xml=\"http://www.w3.org/XML/1998/namespace\"";
    assert!(parse(&format!("<svg {x} {x}/>")).is_ok());
}

/// 長い名前の並べ替えも比べる中で払う（前払いしてから払わずに比べない）。
#[test]
fn long_names_in_sorts_are_paid_as_compared() {
    let e = "e".repeat(70_000);
    let atts: String = (0..400).map(|i| format!(" a{i:05} CDATA #IMPLIED")).collect();
    let src = format!("<!DOCTYPE svg [<!ATTLIST {e}{atts}>]><svg {SVG}/>");
    let o = xml_parse_with(src.as_bytes(), &Limits::DEFAULT);
    assert_eq!(o.check, Check::Ok);
    assert!(o.error.is_none(), "{:?}", o.error);
    // 長い名前の属性が多い要素の重なりの確かめ
    let n = "n".repeat(17_000);
    let attrs: String = (0..200).map(|i| format!(" {n}{i:03}=\"1\"")).collect();
    let src = format!("<svg {SVG}{attrs}/>");
    let o = xml_parse_with(src.as_bytes(), &Limits::DEFAULT);
    assert_eq!(o.check, Check::Ok);
    assert!(o.error.is_none(), "{:?}", o.error);
}

/// ATTLIST の既定の値で足した `b:xmlns` は束ねていない接頭辞の属性として捨て、文書を断らない（ADR-69 (3)）。書いた
/// `b:xmlns` と `xmlns` は文書の順に最初のものが既定の名前空間（roxmltree と同じ）。
#[test]
fn prefixed_xmlns_from_defaults_and_order() {
    let ns = |s: &str| parse(s).map(|d| d.nodes.as_slice().iter().map(xml_ns).collect::<Vec<_>>());
    for uri in ["http://www.w3.org/XML/1998/namespace", "http://www.w3.org/2000/xmlns/", "http://www.w3.org/2000/svg"] {
        let src = format!("<!DOCTYPE svg [<!ATTLIST svg b:xmlns CDATA \"{uri}\">]><svg/>");
        assert_eq!(ns(&src).unwrap(), [NS_NONE], "{uri}");
        let doc = parse(&src).unwrap();
        assert_eq!(doc.attrs_of(doc.node(0).unwrap()).len(), 0);
    }
    assert_eq!(ns("<svg b:xmlns=\"urn:x\" xmlns=\"http://www.w3.org/2000/svg\"/>").unwrap(), [NS_OTHER]);
    assert_eq!(ns("<svg xmlns=\"http://www.w3.org/2000/svg\" b:xmlns=\"urn:x\"/>").unwrap(), [NS_SVG]);
}

/// 壊れた ATTLIST の宣言は表から除くので、要素ごとに回らない（宣言 K × 要素 N の手間にならない）。
#[test]
fn broken_attlists_are_not_walked_per_element() {
    let decls: String = (0..20_000).map(|_| " a CDATA \"&n;\"").collect();
    let src = format!("<!DOCTYPE svg [<!ATTLIST g{decls}>]><svg {SVG}>{}</svg>", "<g/>".repeat(5_000));
    let o = xml_parse_with(src.as_bytes(), &Limits::DEFAULT);
    assert_eq!(o.check, Check::Ok);
    assert!(o.error.is_none());
    // 宣言 2 万 × 要素 5 千（1 億）よりずっと小さい
    assert!(o.build_work < 20_000_000, "{}", o.build_work);
}

/// ATTLIST の既定の値に字そのものとして書いた文書の文字でない文字は、文字の参照と同じに壊れた宣言（当てない）。展開の
/// 上限が入力より小さければ、値の有無によらず断る。
#[test]
fn attlist_literal_chars_and_small_expansion_limit() {
    let src = format!("<!DOCTYPE svg [<!ATTLIST svg a CDATA \"\u{1}\" b CDATA \"ok\">]><svg {SVG}/>");
    let doc = parse(&src).unwrap();
    let b = src.as_bytes();
    let names: Vec<_> = doc.attrs_of(doc.node(0).unwrap()).iter().map(|a| a.local.of(b).to_vec()).collect();
    assert!(names.contains(&b"b".to_vec()) && !names.contains(&b"a".to_vec()));
    let limits = Limits { expanded_bytes: 8, ..Limits::DEFAULT };
    for src in ["<svg a=\"1\"/>", "<svg/><!---->"] {
        assert!(
            matches!(parse_with(src.as_bytes(), &limits), Err(Error::Limit(l)) if l.resource == Resource::Expanded),
            "{src}"
        );
    }
}

/// XML の名前空間（名前空間のない根の svg の文書で SVG にした要素は、XML としては名前空間なし。ADR-78 (2)）。
fn xml_ns(n: &Node) -> u8 {
    if n.flags & FLAG_IMPLIED_SVG != 0 { NS_NONE } else { n.ns }
}

/// 名前空間のない根の svg の文書は、既定の名前空間の宣言のない要素を SVG の要素にして印を付ける（ADR-78 (2)）。
#[test]
fn implied_svg_namespace() {
    let ns = |s: &str| {
        parse(s)
            .unwrap()
            .nodes
            .as_slice()
            .iter()
            .filter(|n| n.kind == KIND_ELEMENT)
            .map(|n| (n.ns, n.flags & FLAG_IMPLIED_SVG != 0))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        ns("<svg><rect/><g xmlns=\"\"><rect/></g><x:a xmlns:x=\"urn:x\"/></svg>"),
        [(NS_SVG, true), (NS_SVG, true), (NS_NONE, false), (NS_NONE, false), (NS_OTHER, false)]
    );
    assert_eq!(ns("<svg xmlns=\"\"><rect/></svg>"), [(NS_NONE, false), (NS_NONE, false)]);
    assert_eq!(ns("<foo><svg/></foo>"), [(NS_NONE, false), (NS_NONE, false)]);
    assert_eq!(
        ns("<svg xmlns=\"http://www.w3.org/2000/svg\"><rect xmlns=\"\"/></svg>"),
        [(NS_SVG, false), (NS_NONE, false)]
    );
}

/// 属性の値が呼ぶ `var(` の印：入力のままの値・参照を解いた値・ATTLIST の既定の値。名前は `(` の直前の全部を、escape
/// を解いて照らす。
#[test]
fn marks_calls_in_attributes() {
    use crate::css::decl::CALL_SUBST;
    use crate::xml::lex::CALL_MATH;
    let all = |dtd: &str, attr: &str| parse(&format!("{dtd}<svg {SVG} {attr}>var(--a) calc(1)</svg>")).unwrap().calls;
    let calls = |dtd: &str, attr: &str| all(dtd, attr) & !CALL_MATH;
    assert_eq!(calls("", "a='red' b='rgb(1,2,3)' c='va r(' d='var --a'"), 0);
    assert_eq!(calls("", "fill='var(--a)'"), CALL_SUBST);
    assert_eq!(calls("", "fill='1 VaR(--a)' x='1'"), CALL_SUBST);
    for v in ["attr(data-x)", "1 ATTR(x px)", "env(x)", "calc(1px + Env(x))", "a&#116;tr(x)"] {
        assert_eq!(calls("", &format!("fill='{v}'")), CALL_SUBST, "{v}");
    }
    assert_eq!(calls("", "fill='attr env (x)' x='tr(1)' y='nv(1)' z='(attr'"), 0);
    // 参照をつないで初めて現れる形・実体の中
    assert_eq!(calls("", "fill='v&#97;r(--a)'"), CALL_SUBST);
    assert_eq!(calls("", "fill='&#x76;ar&#40;--a)'"), CALL_SUBST);
    let dtd = "<!DOCTYPE svg [<!ENTITY v 'var(--a)'><!ENTITY w 'va'>]>";
    assert_eq!(calls(dtd, "fill='&v;'"), CALL_SUBST);
    assert_eq!(calls(dtd, "fill='&w;r(--a)'"), CALL_SUBST);
    assert_eq!(calls(dtd, "fill='&w;'"), 0);
    // 既定の値（借りる値と、置き場に書く値）
    assert_eq!(calls("<!DOCTYPE svg [<!ATTLIST svg fill CDATA 'var(--a)'>]>", ""), CALL_SUBST);
    assert_eq!(calls("<!DOCTYPE svg [<!ENTITY v 'var(--a)'><!ATTLIST svg fill CDATA '&v;'>]>", ""), CALL_SUBST);
    assert_eq!(calls("<!DOCTYPE svg [<!ATTLIST svg fill CDATA 'red'>]>", ""), 0);
    // escape で書いた名前
    for name in [
        "\\76 ar",
        "\\000056ar",
        "v\\41 r",
        "va\\R",
        "v\\000061r",
        "v\\61r",
        "\\var",
        "1 \\76\\61\\72 ",
        "a\\(\\var",
        "\\000076\\000061\\000072",
        "\\61ttr",
        "e\\6e v",
        "a\\74 tr",
    ] {
        for end in ["", "&#10;"] {
            assert_eq!(calls("", &format!("fill='{name}(--a){end}'")), CALL_SUBST, "{name}");
        }
    }
    // ほかの名前・`(` の前でない名前・escape のある、ただの字
    for v in [
        "covar(x,y)",
        "getattr(x)",
        "xenv(x)",
        "attrs(x)",
        "-var(1)",
        "_var(1)",
        "5var(1)",
        "変var(1)",
        "vars(1)",
        "var (1)",
        "hsl(24de\\67 1% 2%)",
        "\\761ar(--a)",
        "\\62 ar(--a)",
        "co\\76 ar(--a)",
        "\\5cvar(1)",
        "\\5909var(1)",
        "\\var",
        "\\76 ar",
        "x\\",
        "C:\\Users\\Robert\\vector\\logo (1).png",
        "$f(\\varphi)$",
        "font-family:\\5b8b;fill:rgb(1,2,3)",
        "--a:\\72;fill:rgb(1,2,3)",
    ] {
        for end in ["", "&#10;"] {
            assert_eq!(calls("", &format!("fill='{v}{end}'")), 0, "{v}");
        }
    }
    // 数学の関数の印（`values::calc` の名前のどれでも。escape は `(` の直前の名前だけを解く）
    for f in "calc -webkit-calc min max clamp round mod rem sin cos tan asin acos atan atan2 pow sqrt hypot log exp abs sign \
              progress CALC Min"
        .split_ascii_whitespace()
    {
        assert_eq!(all("", &format!("x='1' y='{f}(1)'")), CALL_MATH, "{f}");
        assert_eq!(all("", &format!("y='{f}(1)&#10;'")), CALL_MATH, "{f}");
        assert_eq!(all("", &format!("y='1 {f}'")), 0, "{f}");
    }
    assert_eq!(all("", "x='c\\61lc(1)'"), CALL_MATH);
    assert_eq!(all("", "x='cal\\63(1)' y='1'"), CALL_MATH);
    assert_eq!(all("", "x='cal\\63' y='rgb(1,2,3)'"), 0);
    for (v, want) in [
        ("cal\\63 (1)", CALL_MATH),
        ("1 \\6d\\69\\6e(1)", CALL_MATH),
        ("rgb(\\6d\\00006fd(1) 2 3)", CALL_MATH),
        // 名前の終わりだけが合う
        ("\\c\\l\\min(1)", 0),
        ("admin(1)", 0),
        ("5min(1)", 0),
        ("-\\77 ebkit-calc(1)", CALL_MATH),
        ("cal\\63  (1)", 0),
        ("hsl(24de\\67  1% 2%)", 0),
        ("x\\63 calc(1)", 0),
        ("\\78 calcu(1)", 0),
        ("aaaaaaaaaaaaaaaaaaaa\\6d in(1)", 0),
        ("\\63", 0),
        ("\\", 0),
    ] {
        assert_eq!(all("", &format!("x='{v}'")), want, "{v}");
        assert_eq!(all("", &format!("x='{v}&#10;'")), want, "{v}");
    }
    assert_eq!(all("", "x='rgb(1,2,3)' y='url(#a)' z='translate(1) scale(2) rotate(3) matrix(1)'"), 0);
    assert_eq!(all("<!DOCTYPE svg [<!ATTLIST svg fill CDATA 'calc(1)'>]>", ""), CALL_MATH);
    // 長い名前・離れた所の escape
    assert_eq!(calls("", &format!("fill='{}var(1)'", "a".repeat(40))), 0);
    assert_eq!(calls("", &format!("fill='{}\\76 ar(1)'", "a ".repeat(40))), CALL_SUBST);
    assert_eq!(calls("", &format!("fill='\\{}var(1)'", "a".repeat(40))), 0);
    // 塊の境（64 KiB）をまたぐ
    for n in 65530..65540 {
        assert_eq!(calls("", &format!("fill='{}var(--a)&#10;'", " ".repeat(n))), CALL_SUBST, "{n}");
    }
}
