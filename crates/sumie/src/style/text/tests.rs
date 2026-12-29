#![allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::indexing_slicing)]

use super::*;
use crate::cancel::Never;
use crate::error::Stage;
use crate::style::props::{lookup_css, prop};
use crate::style::valid::check;

fn budget() -> Budget<'static> {
    Budget::new(Stage::Parse, u64::MAX, u64::MAX, &Never)
}

fn range(s: &str) -> Span {
    Span::new(0, s.len())
}

fn ctx(attr: bool) -> Ctx {
    Ctx { attr, unitless: attr, numbers: attr, viewport: true }
}

/// CSS の宣言の値を、表の規則で 1 バイトに読む。
fn one(name: &str, value: &str) -> Option<u8> {
    let kind = prop(lookup_css(name.as_bytes()).unwrap()).unwrap().kind;
    let crate::style::props::Kind::Byte(rule) = kind else { panic!("{name}：1 バイトの値でない") };
    let b = budget();
    let got = byte(rule, value.as_bytes(), range(value), ctx(false), &b).unwrap();
    let valid = check(kind, value.as_bytes(), range(value), ctx(false), &b).unwrap();
    assert_eq!(valid, if got.is_some() { Check::Sure } else { Check::Bad }, "{name}: {value}");
    got
}

fn variant(value: &str) -> Option<[u8; 5]> {
    font_variant(value.as_bytes(), range(value), &budget()).unwrap().map(VariantSet::bytes)
}

/// `font-variant` のまとめ（Chrome 159 の計算した値と照らした形）。
#[test]
fn font_variant_shorthand_matches_chrome() {
    for (value, want) in [
        ("small-caps", Some([CAPS_SMALL, 0, 0, 0, 0])),
        ("none", Some([0, VariantSet::NO_LIGATURES, 0, 0, 0])),
        ("normal", Some([0; 5])),
        ("all-small-caps", Some([CAPS_ALL_SMALL, 0, 0, 0, 0])),
        ("small-caps common-ligatures oldstyle-nums", Some([CAPS_SMALL, LIG_ON, NUM_OLDSTYLE, 0, 0])),
        ("common-ligatures SMALL-CAPS", Some([CAPS_SMALL, LIG_ON, 0, 0, 0])),
        ("jis78 full-width ruby", Some([0, 0, 0, 1 | EA_FULL | EA_RUBY, 0])),
        ("super", Some([0, 0, 0, 0, POS_SUPER])),
        ("sub small-caps", Some([CAPS_SMALL, 0, 0, 0, POS_SUB])),
        (
            "ordinal slashed-zero tabular-nums diagonal-fractions",
            Some([0, 0, NUM_ORDINAL | NUM_ZERO | NUM_TABULAR | NUM_DIAGONAL, 0, 0]),
        ),
        // 受けるだけで効かせない（既知の差）
        ("historical-forms", Some([0; 5])),
        ("emoji small-caps", Some([CAPS_SMALL, 0, 0, 0, 0])),
        ("normal small-caps", None),
        ("none small-caps", None),
        ("small-caps small-caps", None),
        ("no-common-ligatures common-ligatures", None),
        ("lining-nums oldstyle-nums", None),
        ("unicase titling-caps", None),
        ("small-caps bogus", None),
        ("bogus", None),
        ("", None),
    ] {
        assert_eq!(variant(value), want, "{value:?}");
    }
}

#[test]
fn one_byte_values_match_chrome() {
    for (name, good, bad) in [
        (
            "font-variant-caps",
            &[
                ("normal", 0),
                ("small-caps", 1),
                ("all-small-caps", 2),
                ("petite-caps", 3),
                ("all-petite-caps", 4),
                ("unicase", 5),
                ("titling-caps", 6),
            ][..],
            &["none", "small-caps small-caps", "common-ligatures", ""][..],
        ),
        (
            "font-variant-ligatures",
            &[
                ("none", 0b1010_1010),
                ("normal", 0),
                ("common-ligatures", 1),
                ("no-common-ligatures", 2),
                ("discretionary-ligatures no-common-ligatures", 0b0110),
                ("historical-ligatures no-contextual", 0b1001_0000),
                ("contextual", 0b0100_0000),
            ],
            &["common-ligatures common-ligatures", "none contextual", "small-caps"],
        ),
        (
            "font-variant-numeric",
            &[
                ("normal", 0),
                ("lining-nums", 1),
                ("oldstyle-nums proportional-nums stacked-fractions ordinal slashed-zero", 0b1110_0110),
            ],
            &["ordinal ordinal", "none", "diagonal-fractions stacked-fractions"],
        ),
        (
            "font-variant-east-asian",
            &[
                ("normal", 0),
                ("jis78", 1),
                ("jis83", 2),
                ("jis90", 3),
                ("jis04", 4),
                ("simplified", 5),
                ("traditional", 6),
                ("full-width", 8),
                ("proportional-width", 16),
                ("ruby jis04 full-width", 0b0010_1100),
            ],
            &["jis04 jis78", "none"],
        ),
        (
            "text-transform",
            &[("none", 0), ("uppercase", 1), ("lowercase", 2), ("CAPITALIZE", 3), ("math-auto", 4)],
            &["full-width", "full-size-kana", "uppercase full-width", "math-auto none", "auto"],
        ),
        ("font-variant-position", &[("normal", 0), ("sub", 1), ("super", 2)], &["none", "sub super"]),
        ("font-synthesis-weight", &[("auto", 1), ("none", 0)], &["weight", "auto none"]),
        ("font-synthesis-style", &[("auto", 1), ("none", 0)], &["oblique-only"]),
        ("font-synthesis-small-caps", &[("auto", 1), ("none", 0)], &["normal"]),
        ("font-optical-sizing", &[("auto", 1), ("none", 0)], &["normal"]),
        (
            "text-spacing-trim",
            &[("space-all", 1), ("trim-start", 2), ("normal", 0), ("space-first", 0)],
            &["trim-both", "trim-all", "auto"],
        ),
        (
            "white-space-collapse",
            &[("collapse", 0), ("preserve", 1), ("preserve-breaks", 4), ("break-spaces", 1)],
            &["preserve-spaces", "discard", "normal", "pre"],
        ),
        ("text-wrap-mode", &[("wrap", 2), ("nowrap", 0)], &["balance", "auto", "wrap wrap"]),
        (
            "text-wrap",
            &[
                ("wrap", 2),
                ("NOWRAP", 0),
                ("balance", 2),
                ("nowrap balance", 0),
                ("pretty wrap", 2),
                ("stable", 2),
                ("auto", 2),
            ],
            &["wrap nowrap", "avoid-orphans", "wrap balance pretty", "balance pretty", "10px"],
        ),
        (
            "white-space",
            &[
                // 1 の位が空白を残す、2 の位が折り返す、4 の位が改行を残す
                ("normal", 2),
                ("pre", 1),
                ("nowrap", 0),
                ("pre-wrap", 3),
                ("break-spaces", 3),
                ("pre-line", 6),
                ("collapse", 2),
                ("preserve", 3),
                ("collapse nowrap", 0),
                ("nowrap preserve", 1),
                ("preserve wrap", 3),
                ("wrap", 2),
                ("break-spaces nowrap", 1),
                ("preserve-breaks nowrap", 4),
            ],
            &[
                "balance",
                "collapse balance",
                "pre nowrap",
                "nowrap pre",
                "preserve preserve",
                "wrap nowrap",
                "discard",
                "preserve-spaces",
                "none",
                "auto",
                "pre none",
                "",
            ],
        ),
        (
            "text-decoration",
            &[
                ("none", 0),
                ("underline", 1),
                ("underline overline", 3),
                ("blink", 0),
                ("overline blink line-through", 6),
                ("red", 0),
                ("underline red wavy 2px", 0x41),
                ("wavy underline", 0x41),
                ("spelling-error", 8),
                ("auto", 0),
                ("underline 10%", 1),
                ("underline -3px", 1),
                ("rgb(1,2,3) underline", 1),
                ("currentColor", 0),
                ("UNDERLINE", 1),
                ("0 underline", 1),
                ("none red", 0),
                ("grammar-error red", 8),
                // 読まない色も、線の種類は残す
                ("underline CanvasText", 1),
                ("-webkit-link overline", 2),
                ("underline oklch(0.7 0.1 20 / 50%) wavy", 0x41),
                ("color-mix(in srgb, red, rgb(0 0 0 / .5)) underline", 1),
                ("underline rgb(from red r g b)", 1),
                ("light-dark(red, blue)", 0),
            ],
            &[
                "underline none",
                "underline spelling-error",
                "underline auto 3px",
                "underline underline",
                "blink blink",
                "underline 3",
                "underline red overline",
                "bogus",
                "underline solid dashed",
                "underline skip-ink",
                "red blue",
                "underline foo(1)",
                "underline from",
                "underline lab(1 2 3) red",
                "underline rgb(red r g b)",
                "underline rgb(from red r \"a\n g b)",
                "underline rgb(from red r url(a b) g b)",
                "",
            ],
        ),
        (
            "text-shadow",
            &[
                ("none", 0),
                ("1px 2px", 1),
                ("1px 2px 3px red", 1),
                ("red 0 -1em", 1),
                ("currentcolor 1px 1px 0, 2px 2px blue", 1),
                ("oklch(0.7 0.1 20) 1px 1px", 1),
                ("NONE", 0),
            ],
            &[
                "1px",
                "red",
                "1px 2px -3px",
                "1px 2px 3px 4px",
                "1px red 2px",
                "red 1px 1px blue",
                "1px 1px,",
                ", 1px 1px",
                "none, 1px 1px",
                "none none",
                "1px 10%",
                "1 1",
                "inset 1px 1px",
                "",
            ],
        ),
        (
            "text-decoration-line",
            &[("none", 0), ("underline", 1), ("blink overline", 2), ("grammar-error", 8)],
            &["underline none", "underline red", "wavy", ""],
        ),
    ] {
        for &(value, want) in good {
            assert_eq!(one(name, value), Some(want), "{name}: {value}");
        }
        for value in bad {
            assert_eq!(one(name, value), None, "{name}: {value}");
        }
    }
    // 属性の `text-decoration` は単位のない太さも受ける（Chrome と同じ）
    let v = "underline 3";
    let b = byte(ByteRule::Decoration, v.as_bytes(), range(v), ctx(true), &budget()).unwrap();
    assert_eq!(b, Some(LINE_UNDER));
}

#[test]
fn font_synthesis_shorthand_matches_chrome() {
    for (value, want) in [
        ("none", Some([0, 0, 0])),
        ("weight", Some([1, 0, 0])),
        ("style", Some([0, 1, 0])),
        ("small-caps", Some([0, 0, 1])),
        ("style weight", Some([1, 1, 0])),
        ("weight style small-caps", Some([1, 1, 1])),
        ("position", None),
        ("weight weight", None),
        ("auto", None),
        ("none weight", None),
        ("", None),
    ] {
        assert_eq!(font_synthesis(value.as_bytes(), range(value), &budget()).unwrap(), want, "{value:?}");
    }
}

fn feature_list(value: &str) -> Option<Vec<(String, i32)>> {
    let mut out = Vec::new();
    let ok = features(value.as_bytes(), range(value), &budget(), &mut |t, v| {
        out.push((String::from_utf8(t.to_vec()).unwrap(), v));
        Ok(())
    })
    .unwrap();
    ok.then_some(out)
}

#[test]
fn feature_settings_match_chrome() {
    let l = |v: &[(&str, i32)]| Some(v.iter().map(|&(t, v)| (t.to_string(), v)).collect::<Vec<_>>());
    for (value, want) in [
        ("normal", l(&[])),
        ("\"liga\"", l(&[("liga", 1)])),
        ("\"liga\" 0", l(&[("liga", 0)])),
        ("\"liga\" on, \"kern\" off", l(&[("liga", 1), ("kern", 0)])),
        ("'abcd' 2", l(&[("abcd", 2)])),
        ("\"liga\" -1", l(&[("liga", -1)])),
        ("\"li\\67 a\"", l(&[("liga", 1)])),
        ("\"li a\" 3", l(&[("li a", 3)])),
        ("\"liga\" 99999999999", l(&[("liga", i32::MAX)])),
        ("\"liga\" 0, \"liga\" 1", l(&[("liga", 0), ("liga", 1)])),
        ("\"liga\" ON", l(&[("liga", 1)])),
        ("\"liga\" +1", l(&[("liga", 1)])),
        ("\"abc\"", None),
        ("\"abcde\"", None),
        ("liga", None),
        ("\"liga\" 1.5", None),
        ("\"liga\" 1e0", None),
        ("\"liga\" 1 1", None),
        ("\"liga\",", None),
        ("normal, \"liga\"", None),
        ("\"\u{3042}abc\"", None),
        ("\"\"", None),
        ("", None),
    ] {
        assert_eq!(feature_list(value), want, "{value:?}");
    }
}

#[test]
fn variation_settings_match_chrome() {
    let list = |value: &str| {
        let mut out = Vec::new();
        let ok = variations(value.as_bytes(), range(value), &budget(), &mut |t, v| {
            out.push((t, v));
            Ok(())
        })
        .unwrap();
        ok.then_some(out)
    };
    for (value, want) in [
        ("normal", Some(vec![])),
        ("\"wght\" 400", Some(vec![(*b"wght", 400.0)])),
        ("\"wght\" 400, \"wdth\" 50.5", Some(vec![(*b"wght", 400.0), (*b"wdth", 50.5)])),
        ("\"wght\" -5", Some(vec![(*b"wght", -5.0)])),
        ("\"wght\" 1e3", Some(vec![(*b"wght", 1000.0)])),
        ("\"wght\"", None),
        ("\"wght\" on", None),
        ("\"wgh\" 4", None),
        ("\"wght\" 400,", None),
        ("\"wght\" 400 500", None),
        ("\"wght\" 10px", None),
        ("\"wght\" 1e999", None),
    ] {
        assert_eq!(list(value), want, "{value:?}");
    }
}

#[test]
fn size_adjust_matches_chrome() {
    let some = |metric, value| Some(SizeAdjust { metric, value });
    for (value, want) in [
        ("none", Some(SizeAdjust::NONE)),
        ("0.5", some(ADJUST_EX, Some(0.5))),
        ("0", some(ADJUST_EX, Some(0.0))),
        ("ex-height 0.5", some(ADJUST_EX, Some(0.5))),
        ("cap-height 0.7", some(ADJUST_CAP, Some(0.7))),
        ("ch-width 0.5", some(ADJUST_CH, Some(0.5))),
        ("ic-width 1", some(ADJUST_IC_WIDTH, Some(1.0))),
        ("ic-height 1", some(ADJUST_IC_HEIGHT, Some(1.0))),
        ("from-font", some(ADJUST_EX, None)),
        ("cap-height from-font", some(ADJUST_CAP, None)),
        ("-0.5", None),
        ("0.5 ex-height", None),
        ("ex-height", None),
        ("auto", None),
        ("50%", None),
        ("1.5px", None),
        ("cap-height none", None),
        ("", None),
    ] {
        assert_eq!(
            size_adjust(value.as_bytes(), range(value), MathAt::shape(true, false), &budget()).unwrap(),
            want,
            "{value:?}"
        );
    }
}

#[test]
fn family_names_are_read_like_chrome() {
    let read = |value: &str| {
        let mut out: Vec<(String, bool)> = Vec::new();
        families(value.as_bytes(), range(value), &budget(), &mut |p| {
            match p {
                FamilyPart::Start { quoted } => out.push((String::new(), quoted)),
                FamilyPart::Char(c) => out.last_mut().unwrap().0.push(c),
            }
            Ok(())
        })
        .unwrap();
        out
    };
    let l = |v: &[(&str, bool)]| v.iter().map(|&(n, q)| (n.to_string(), q)).collect::<Vec<_>>();
    // 引用符のない名前は、続く空白・注釈・改行を空白 1 つに。引用符の中はそのまま
    assert_eq!(read("Foo   Bar , 'A  b', serif"), l(&[("Foo Bar", false), ("A  b", true), ("serif", false)]));
    assert_eq!(read("A/* x */B\n C,\"serif\""), l(&[("A B C", false), ("serif", true)]));
    // escape は解く（空白の escape は名前の中の空白）
    assert_eq!(read("F\\6f o\\ Bar, '\\3042'"), l(&[("Foo Bar", false), ("\u{3042}", true)]));
    assert_eq!(read("''"), l(&[("", true)]));
}

/// 種つきの変異：どの読みも落ちず、同じ入力で同じ答えになり、1 度の払いが中止の間隔を超えず、手間が長さに比例する。
#[test]
fn mutated_values_are_safe() {
    let seeds: [&str; 6] = [
        "small-caps common-ligatures oldstyle-nums jis04 ruby super",
        "\"liga\" 0, 'kern' on, \"a\\62 cd\" -3",
        "\"wght\" 400.5, \"wdth\" 1e2",
        "underline wavy red 10% overline",
        "cap-height from-font",
        "Foo  Bar, 'A\\\nB', \"\\3042\", serif",
    ];
    let dict: &[&[u8]] =
        &[b"\"", b"'", b"\\", b",", b"(", b")", b" ", b"/*", b"*/", b"normal", b"none", b"%", b"\n", b"-"];
    for data in sumie_testkit::mutate::cases(0x5354_4558, 4_000, &seeds.map(str::as_bytes), dict, 256) {
        let r = Span::new(0, data.len());
        let run = || {
            let b = budget();
            let mut n = 0u64;
            let mut out = [false; 6];
            out[0] = font_variant(&data, r, &b).unwrap().is_some();
            out[1] = font_synthesis(&data, r, &b).unwrap().is_some();
            out[2] = features(&data, r, &b, &mut |_, _| Ok(())).unwrap();
            out[3] = variations(&data, r, &b, &mut |_, _| Ok(())).unwrap();
            out[4] = size_adjust(&data, r, MathAt::shape(true, false), &b).unwrap().is_some();
            for rule in [ByteRule::WhiteSpace, ByteRule::Decoration, ByteRule::DecorationLine, ByteRule::Variant(1)] {
                out[5] |= byte(rule, &data, r, ctx(false), &b).unwrap().is_some();
            }
            families(&data, r, &b, &mut |_| {
                n += 1;
                Ok(())
            })
            .unwrap();
            assert!(b.max_spend() < crate::budget::CANCEL_INTERVAL);
            (out, n, b.work())
        };
        let (a, b) = (run(), run());
        assert_eq!(a, b);
        assert!(a.2 <= 2_000 + 4_000 * data.len() as u64, "{} バイトで {}", data.len(), a.2);
    }
}
