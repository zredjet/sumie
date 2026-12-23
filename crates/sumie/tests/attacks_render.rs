//! Kura の `crates/kura-engine/src/codec/svg.rs` の試験にある描く段の爆弾（`huge_pattern_tiles_are_refused`・
//! `nested_pattern_clones_are_refused_before_usvg`・`render_budget_refuses_resource_bombs`・
//! `redrawn_points_are_charged_per_reference`）の形を、M4（フィルタ）・M5（文字）の部分を除いて、描く段まで既定の上限で
//! 通す（M3 の完了条件。ADR-190 (2)）。
//!
//! どの例も 128 KiB のスタックで `fuzzing::render_ops_limited` に既定の上限（`Limits::DEFAULT`・`RenderLimits::DEFAULT`）で
//! 通し、段ごとの見積もり ≥ 実際（手間・確保の山・持ち続ける量）・見積もりが断れば次の段も同じに断る（D2）・範囲の描画が全体
//! （大きなキャンバスは広げた範囲）と同じ・同じ画素と、ヒープの山と確保の合計・回数 ≤ 数えた量を確かめる。そのうえで、公開の
//! 口（`parse` → `estimate_build` → `build` → `Tree::estimate`）で、どの段のどの上限で断るか（断らずに描くか）を照らす。
//!
//! 期待は Kura と同じでなく、この描画器の仕様に合わせる：Kura が断る形でも、この描画器が上限の内で描けるもの（キャンバスで
//! 切ったタイル・同じ鍵のタイルの共有・キャンバスで切った層）は描けば合格とする（ADR-190 (2)。Kura の試験の期待との食い違い
//! は M7 で Kura に取り込むときに Kura の側で直す）。同じ形の入力は `gen-heavy` の `bomb-*`（architecture.md §10）にもあり、
//! `bench-sumie` が時間を測る。

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::arithmetic_side_effects
)]

use sumie::fuzzing::{Check, StageOutcome, render_ops_limited};
use sumie::{Error, Limits, Never, ParseOptions, RenderLimits, RenderOptions, Resource, Resources, Stage};
use sumie_testkit::alloc::{Heap, assert_heap_within, measure};
use sumie_testkit::stack::on_small_stack;

/// 描く段まで通した結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Seen {
    /// 描く前に、この段のこの上限で断った
    Refused(Stage, Resource),
    /// 上限の内で描いた（背景のほかの画素を描いたか）
    Drawn { drew: bool },
    /// 断らず、計画が描く項目を 1 つも作らなかった（結果が透明と決まった filter の要素だけの文書）
    Skipped,
}

const DRAWN: Seen = Seen::Drawn { drew: true };
const BLANK: Seen = Seen::Drawn { drew: false };

/// 公開の口で、既定の上限のどの段で断るか（断らなければ `None`）。読む段と木を作る段の見積もりより先は、上限のほかの
/// 誤りを返さない。
fn refusal(svg: &str) -> Option<(Stage, Resource)> {
    let limit = |e: Error| match e {
        Error::Limit(l) => Some((l.stage, l.resource)),
        e => panic!("上限のほかの誤り {e:?}"),
    };
    let d = sumie::parse(svg.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
    if let Err(e) = d.estimate_build(&Resources::NONE, &Never) {
        return limit(e);
    }
    let tree = d.build(&Resources::NONE, &Never).unwrap();
    match tree.estimate(&RenderOptions::DEFAULT, &Never) {
        Ok(_) => None,
        Err(e) => limit(e),
    }
}

/// 段の確かめのヒープ：山・確保の合計・回数 ≤ 数えた量、返していない確保がない（tests/mutate.rs と同じ）。
#[track_caller]
fn assert_stage_heap(heap: &Heap, out: &StageOutcome, what: &str) {
    assert_heap_within(heap, out.counted_peak, 0, what);
    assert!(heap.total <= out.counted_total, "{what}：確保の合計 {} > 数えた {}", heap.total, out.counted_total);
    assert!(heap.count <= out.counted_count, "{what}：確保の回数 {} > 数えた {}", heap.count, out.counted_count);
    assert_eq!(heap.current, 0, "{what}：返していない確保");
}

/// 128 KiB のスタックで描く段まで既定の上限で通し、不変の条件とヒープを確かめて、断った段か描いたかを返す。
/// 頭の 4 バイトは倍率 1・範囲をキャンバスの中ほどから右下の角まで（大きなキャンバスは 128 × 128 まで）。
#[track_caller]
fn run(name: &str, svg: &str) -> Seen {
    let mut data = vec![8u8, 128, 128, 0];
    data.extend_from_slice(svg.as_bytes());
    let (out, heap) = on_small_stack(move || {
        measure(|| render_ops_limited(&data, &Resources::NONE, &Limits::DEFAULT, &RenderLimits::DEFAULT))
    });
    assert_eq!(out.check, Check::Ok, "{name}");
    assert_stage_heap(&heap, &out, name);
    match refusal(svg) {
        Some((stage, resource)) => {
            assert!(!out.reached, "{name}：公開の口は断るのに確かめが描く段まで届いた");
            Seen::Refused(stage, resource)
        }
        None if out.reached => Seen::Drawn { drew: out.drew },
        None => {
            assert!(!out.drew, "{name}：描く項目がないのに画素を描いた");
            Seen::Skipped
        }
    }
}

const X: &str = r#"xmlns="http://www.w3.org/2000/svg""#;

/// 幅 `w` の正方形のキャンバスの文書。
fn svg(w: u32, body: &str) -> String {
    format!(r#"<svg {X} width="{w}" height="{w}">{body}</svg>"#)
}

// ---- pattern のタイル（Kura：huge_pattern_tiles_are_refused） ----

/// 外接矩形の比の巨大なタイル・入れ子の 40000² のタイル・mask の中の同じ楕円は、上限の内で描く（Kura は断る）。ふつうの
/// 2 × 2 のタイルも描く。フィルタの `feImage` の形は M4。描くか何も描かないかは Chrome と同じ（2026-12-05 に照らした）。
#[test]
fn huge_pattern_tiles_are_drawn_within_limits() {
    let x = format!(r#"{X} width="16" height="12" viewBox="0 0 8 6""#);
    let pat = r#"<pattern id="p" width="3" height="2"><rect width="1" height="1"/></pattern>"#;
    let big = r#"<ellipse id="e" cx="4" cy="3" rx="46666" ry="46666" fill="url(#p)"/>"#;
    let huge = format!(r#"<svg {x}><defs>{pat}</defs>{big}</svg>"#);
    // タイルの中身の rect（楕円の外接矩形の角）はキャンバスのずっと外なので、キャンバスには何も描かない
    assert_eq!(run("huge", &huge), BLANK);
    let nested = format!(
        r#"<svg {x}><defs><pattern id="q" width="40000" height="40000" patternUnits="userSpaceOnUse"><rect width="1" height="1"/></pattern><pattern id="p" width="2" height="2" patternUnits="userSpaceOnUse"><rect width="2" height="2" fill="url(#q)"/></pattern></defs><rect width="8" height="6" fill="url(#p)"/></svg>"#
    );
    // 40000² のタイルの格子は面積を 2048² に縮める（Chrome と同じ。ADR-114 (3)）ので、1 × 1 の rect は画素に残らない
    assert_eq!(run("nested", &nested), BLANK);
    let mask = format!(
        r#"<svg {x}><defs>{pat}<mask id="m">{big}</mask></defs><rect width="8" height="6" mask="url(#m)"/></svg>"#
    );
    assert_eq!(run("mask", &mask), BLANK);
    let fine = format!(
        r#"<svg {x}><defs><pattern id="p" width="2" height="2" patternUnits="userSpaceOnUse"><rect width="1" height="1"/></pattern></defs><rect width="8" height="6" fill="url(#p)"/></svg>"#
    );
    assert_eq!(run("fine", &fine), DRAWN);
}

// ---- pattern の入れ子（Kura：nested_pattern_clones_are_refused_before_usvg） ----

/// objectBoundingBox の pattern の入れ子 `levels` 段（`p0` の上に段ごとに 2 倍に増える。Kura の試験は 23 段）。`inherit` は
/// 受け継いだ fill（使う図形ごとに数える）。
fn nested_patterns(levels: u32, inherit: bool) -> String {
    let mut defs = String::from(r#"<pattern id="p0" width=".5" height=".5"><rect width="1" height="1"/></pattern>"#);
    for i in 1..=levels {
        let p = i - 1;
        defs.push_str(&if inherit {
            format!(
                r#"<pattern id="p{i}" width=".5" height=".5"><g fill="url(#p{p})"><rect width=".5" height=".5"/><rect x=".5" width=".5" height=".5"/></g></pattern>"#
            )
        } else {
            format!(
                r#"<pattern id="p{i}" width=".5" height=".5"><rect width=".5" height=".5" fill="url(#p{p})"/><rect x=".5" width=".5" height=".5" fill="url(#p{p})"/></pattern>"#
            )
        });
    }
    svg(8, &format!(r#"<defs>{defs}</defs><rect width="8" height="8" fill="url(#p{levels})"/>"#))
}

/// 22・23 段（23 段は Kura の形）は木を作る段の見積もりが展開の数（`Instances`）で断る（Kura も断る）。16 段（`gen-heavy`
/// の `bomb-pattern-nesting`）は上限の内で描く。
#[test]
fn nested_pattern_clones_are_refused_before_the_tree() {
    for inherit in [false, true] {
        for levels in [22, 23] {
            let seen = run(&format!("入れ子 {levels} 段 {inherit}"), &nested_patterns(levels, inherit));
            assert_eq!(seen, Seen::Refused(Stage::EstimateBuild, Resource::Instances), "{levels} 段 {inherit}");
        }
        assert_eq!(run("入れ子 16 段", &nested_patterns(16, inherit)), DRAWN, "16 段 {inherit}");
    }
    // 浅い pattern を 1,000 回使うものは描く
    let shallow = svg(
        8,
        &format!(
            r#"<defs><pattern id="a" width=".5" height=".5"><circle r=".2" cx=".25" cy=".25"/></pattern></defs>{}"#,
            r#"<rect width="8" height="8" fill="url(#a)"/>"#.repeat(1000)
        ),
    );
    assert_eq!(run("浅い 1,000 回", &shallow), DRAWN);
}

// ---- 層・遠い座標・細かい hatch（Kura：render_budget_refuses_resource_bombs） ----

/// 16384² のキャンバスの不透明度の群の巨大な rect：層をキャンバスで切るので、上限の内で描く（Kura は断る。大きな
/// キャンバスは範囲だけを描いて確かめる）。フィルタの形（feFlood・feMorphology・feTurbulence・ぼかし・
/// feConvolveMatrix）は M4。
#[test]
fn canvas_sized_layer_is_drawn() {
    let layer = svg(16_384, r#"<g opacity=".5"><rect x="-1e6" y="-1e6" width="2e6" height="2e6"/></g>"#);
    assert_eq!(run("layer", &layer), DRAWN);
}

/// 変形のあとの座標が極端な楕円の線は、描く前の見積もりの段の手間で断る（Kura も断る）。
#[test]
fn far_stroked_ellipse_is_refused_before_drawing() {
    let far = svg(16, r#"<g transform="rotate(11 4 3)"><ellipse cx="4" cy="3" ry="1.3e37" stroke="black"/></g>"#);
    assert_eq!(run("far", &far), Seen::Refused(Stage::Estimate, Resource::Work));
}

/// ふつうの SVG：600 本の細い線の pattern を 2,000 の rect で使い、mask と不透明度を掛けたもの（Kura の `fine` から
/// ぼかしを除いたもの。ぼかしは M4）は上限の内で描く。太さ 0.01 の細い線の α は 8 ビットの式で 1/255 になり（ADR-183）、
/// 画素の覆いを掛けると 0 に丸まるので、Chrome と同じに何も描かない。
#[test]
fn shared_fine_hatch_is_drawn() {
    let lines: String = (0..600)
        .map(|i| format!(r#"<line x1="{i}" y1="0" x2="{i}" y2="8" stroke="black" stroke-width=".01"/>"#))
        .collect();
    let rects: String = (0..2_000)
        .map(|i| format!(r#"<rect x="{}" y="{}" width="5" height="5" fill="url(#h)"/>"#, i % 40 * 6, i / 40 * 6))
        .collect();
    let fine = svg(
        256,
        &format!(
            r#"<defs><pattern id="h" width="8" height="8" patternUnits="userSpaceOnUse">{lines}</pattern><mask id="m"><rect width="256" height="256" fill="white"/></mask></defs><g opacity=".8" mask="url(#m)">{rects}</g>"#
        ),
    );
    assert_eq!(run("fine-hatch", &fine), BLANK);
}

// ---- 入れ子の型紙（ADR-211） ----

/// 型紙の範囲の間にほかの型紙の節と群が入る形（`n` は入れ子の深さ・並びの数・参照の数）：
/// - `deep`：mask の中の群の中に次の mask。どの mask も 1 度ずつ参照する
/// - `wide`：mask の中の defs に `n` 個の mask（どれも参照する）。外の mask を `n` 度参照する
/// - `groups`：`n` 段の不透明度の群のいちばん中に mask。その mask を `n` 度参照する
/// - `empty`：mask だけを持つ不透明度の群を `n` 個並べたあとの mask を `n` 度参照する
fn nested_templates(kind: &str, n: usize) -> String {
    let rect = |w: u32, extra: &str| format!(r#"<rect width="{w}" height="5" {extra}/>"#);
    let masked = |id: &str| rect(3, &format!(r#"mask="url(#{id})""#));
    let each = |f: &dyn Fn(usize) -> String| -> String { (0..n).map(f).collect() };
    let body = match kind {
        "deep" => {
            let mut body = String::new();
            for k in 0..n {
                body = format!(
                    r##"<g opacity=".5"><mask id="t{k}" width="1" height="1">{body}</mask>{}{}</g>"##,
                    rect(5, r##"fill="#c63""##),
                    rect(4, "")
                );
            }
            format!("{body}{}", each(&|k| masked(&format!("t{k}"))))
        }
        "wide" => format!(
            r#"<mask id="T"><defs>{}</defs>{}</mask>{}{}"#,
            each(&|k| format!(r#"<mask id="m{k}">{}</mask>"#, rect(5, ""))),
            rect(9, r##"fill="#fff""##),
            each(&|k| masked(&format!("m{k}"))),
            each(&|_| masked("T"))
        ),
        "groups" => format!(
            r#"{}<mask id="T">{}</mask>{}{}{}"#,
            r#"<g opacity=".9">"#.repeat(n),
            rect(9, r##"fill="#fff""##),
            rect(1, ""),
            format!("{}</g>", rect(2, "")).repeat(n),
            each(&|_| masked("T"))
        ),
        _ => format!(
            r#"{}<mask id="T">{}</mask>{}{}"#,
            each(&|k| format!(r#"<g opacity=".5"><mask id="e{k}"/></g>"#)),
            rect(9, r##"fill="#fff""##),
            each(&|k| masked(&format!("e{k}"))),
            each(&|_| masked("T"))
        ),
    };
    svg(16, &body)
}

/// 入れ子の型紙は、どの段も見積もりの内で描く（木を作る段は型紙の節の並びを参照ごとに、持ち主の同じ節と群だけを鎖で
/// たどる。範囲をなめていたときは、間に入った型紙の数 × 参照の数の手間で見積もりを超え、木を作る段が自分の見積もりの
/// 上限で断った：この形では深さ 332 から、defs の中の並びは 204 個から、中身が型紙だけの群は 6,961 個から。ADR-211）。
/// `groups`（同じ位置で始まる外の群）は、範囲をなめていたときも深さの上限 1,024 の内では見積もりの内だった：群の始まり
/// だけの位置を通る並びが、小さいスタックで描く段まで通ることを見る。
#[test]
fn nested_templates_are_drawn_within_estimates() {
    for (kind, n) in [("deep", 480), ("wide", 400), ("wide", 3000), ("groups", 480), ("empty", 12_000)] {
        assert_eq!(run(&format!("{kind} {n}"), &nested_templates(kind, n)), DRAWN, "{kind} {n}");
    }
}

// ---- 参照ごとの描き直し（Kura：redrawn_points_are_charged_per_reference） ----

/// タイルいっぱいの曲線（4,000 本の 3 次曲線）を、pattern・clipPath・mask（userSpaceOnUse）に入れて `refs` 回参照する。
/// Kura の文字の形は M5 なので曲線に替える。曲線は 2 本ずつ同じ曲線を行って戻るので、囲む面積は 0（Chrome と同じに何も
/// 描かない。手間だけを試す）。
fn redrawn(kind: &str, refs: usize) -> String {
    let curves = " C64 0 0 64 64 64 C0 64 64 0 0 0".repeat(2_000);
    let (defs, attr) = match kind {
        "pattern" => (
            format!(
                r#"<pattern id="p" patternUnits="userSpaceOnUse" width="64" height="64"><path d="M0 0{curves}"/></pattern>"#
            ),
            r#"fill="url(#p)""#,
        ),
        "clip" => (format!(r#"<clipPath id="c"><path d="M0 0{curves}"/></clipPath>"#), r#"clip-path="url(#c)""#),
        _ => (
            format!(r##"<mask id="m" maskUnits="userSpaceOnUse"><path d="M0 0{curves}" fill="#fff"/></mask>"##),
            r#"mask="url(#m)""#,
        ),
    };
    svg(64, &format!(r#"<defs>{defs}</defs>{}"#, format!(r#"<rect width="10" height="10" {attr}/>"#).repeat(refs)))
}

/// 4 回の参照はどれも描く。3,000 回：pattern は同じ鍵のタイルを共有して描く（Kura は断る）。clipPath・mask は参照ごとに
/// 切り抜きを描き直すので、描く前の見積もりの段の手間で断る（Kura も断る）。
#[test]
fn redrawn_points_are_charged_per_reference() {
    for kind in ["pattern", "clip", "mask"] {
        assert_eq!(run(&format!("{kind} 4"), &redrawn(kind, 4)), BLANK, "{kind}");
    }
    assert_eq!(run("pattern 3000", &redrawn("pattern", 3000)), BLANK);
    for kind in ["clip", "mask"] {
        let seen = run(&format!("{kind} 3000"), &redrawn(kind, 3000));
        assert_eq!(seen, Seen::Refused(Stage::Estimate, Resource::Work), "{kind}");
    }
}

/// 細かい破線（1 本の path が見える部分 約 45 万本の破線になる。区切りは約 90 万）：1 本は描き、1,000 本は計画の手間で断る（Kura と同じ）。
#[test]
fn fine_dashes_are_charged_per_dash() {
    let dashes = |n: usize| {
        svg(64, &r##"<path d="M0 0 L64 64" fill="none" stroke="#000" stroke-dasharray="0.0001"/>"##.repeat(n))
    };
    assert_eq!(run("dashes 1", &dashes(1)), DRAWN);
    assert_eq!(run("dashes 1000", &dashes(1000)), Seen::Refused(Stage::Plan, Resource::Work));
}

/// 色の段を深く連ねても、1 回の払いが中止の間隔を超えない（深さ `MAX_CHAIN` ごとに区画に置き、1 画素の読みの手間を抑える。
/// ADR-207 (13)。E1a の 1 回目のレビュー：線形と sRGB を交互にした 213 段・1 つの空間の 654 段で 1 画素の払いが 2¹⁶ を超えた）。
#[test]
fn deep_color_chains_are_paid_within_the_cancel_interval() {
    for (n, alternate) in [(213usize, true), (700, false), (3000, true)] {
        let prims: String = (0..n)
            .map(|i| {
                let space = if alternate && i % 2 == 1 { "sRGB" } else { "linearRGB" };
                format!(r#"<feColorMatrix type="saturate" values="0.9" color-interpolation-filters="{space}"/>"#)
            })
            .collect();
        let body = format!(
            r##"<filter id="f" x="0" y="0" width="1" height="1">{prims}</filter><rect width="8" height="8" fill="#c08040" filter="url(#f)"/>"##
        );
        assert_eq!(run(&format!("chain {n}"), &svg(8, &body)), DRAWN, "{n}");
    }
}

/// 半径 1e6 の feMorphology（Kura の `render_budget_refuses_resource_bombs` の手間の爆弾：256² のキャンバス・±1e6 の領域）は、
/// 上限の内で描く（Kura は断る）：半径は 256 画素で頭打ちで、1 本の行の手間は半径に依らない（ADR-212）。既定の erode は 256² の
/// 矩形をすべて削り（何も描かない）、dilate は窓の分だけ広がる。dilate を連ねたものは、要る範囲がプリミティブごとに 256 画素ずつ
/// 広がり、長く連ねると描く段の手間の見積もりで断る。
#[test]
fn huge_morphology_radii_stay_within_estimates() {
    let region = r#"filterUnits="userSpaceOnUse" x="-1e6" y="-1e6" width="2e6" height="2e6""#;
    let bomb = |w: u32, prims: &str| {
        svg(w, &format!(r#"<filter id="f" {region}>{prims}</filter><rect width="{w}" height="{w}" filter="url(#f)"/>"#))
    };
    assert_eq!(run("erode 1e6", &bomb(256, r#"<feMorphology radius="1e6"/>"#)), BLANK);
    let dilate = r#"<feMorphology operator="dilate" radius="1e6"/>"#;
    assert_eq!(run("dilate 1e6", &bomb(256, dilate)), DRAWN);
    // 片方の軸だけ・読める端の半径（1e38）・Chrome の断る数の書き方（1e300：壊れた文法で入りのまま）・拡大した群の下（局所の
    // 画素で頭打ち）・回した群の下（局所の面）
    assert_eq!(run("dilate 1e6 0", &bomb(64, r#"<feMorphology operator="dilate" radius="1e6 0"/>"#)), DRAWN);
    assert_eq!(run("dilate 0 1e38", &bomb(64, r#"<feMorphology operator="dilate" radius="0 1e38"/>"#)), DRAWN);
    assert_eq!(run("dilate 0 1e300", &bomb(64, r#"<feMorphology operator="dilate" radius="0 1e300"/>"#)), DRAWN);
    let under = |t: &str| {
        svg(
            64,
            &format!(
                r#"<filter id="f" {region}>{dilate}</filter><g transform="{t}"><rect width="2" height="2" filter="url(#f)"/></g>"#
            ),
        )
    };
    assert_eq!(run("scale 1e3", &under("scale(1e3)")), DRAWN);
    assert_eq!(run("rotate", &under("translate(20 9) rotate(30) scale(9)")), DRAWN);
    // 連ねた dilate と、erode と dilate の交互
    assert_eq!(run("dilate × 3", &bomb(64, &dilate.repeat(3))), DRAWN);
    let both = format!(r#"<feMorphology radius="3"/>{dilate}"#);
    assert_eq!(run("erode・dilate × 2", &bomb(64, &both.repeat(2))), DRAWN);
    assert_eq!(run("dilate × 40", &bomb(256, &dilate.repeat(40))), Seen::Refused(Stage::Render, Resource::Work));
    assert_eq!(run("dilate × 3000", &bomb(256, &dilate.repeat(3000))), Seen::Refused(Stage::Render, Resource::Work));
}

/// 面積いっぱい（16 × 16 = 256）の feConvolveMatrix：1 画素の手間は核の面積に比例し、既定の上限の内なら描く。±1e6 の領域でも
/// 要る範囲はキャンバスから核の分だけ広がるだけで、長く連ねると描く段の手間の見積もりで断る。面積が 256 を超える核（Kura の
/// `render_budget_refuses_resource_bombs` の order 200。Kura は断る）・数の合わない核・あふれうる値の核は、核を作らず透明
/// （ADR-213）。
#[test]
fn full_area_convolutions_stay_within_estimates() {
    let region = r#"filterUnits="userSpaceOnUse" x="-1e6" y="-1e6" width="2e6" height="2e6""#;
    let bomb = |w: u32, prims: &str| {
        svg(
            w,
            &format!(
                r##"<filter id="f" {region}>{prims}</filter><rect width="{w}" height="{w}" fill="#c08040" filter="url(#f)"/>"##
            ),
        )
    };
    let k256 = vec!["0.004"; 256].join(" ");
    let shaped =
        |order: &str, more: &str| format!(r#"<feConvolveMatrix order="{order}" kernelMatrix="{k256}" {more}/>"#);
    let conv = |more: &str| shaped("16", more);
    for more in [
        "",
        r#"edgeMode="wrap""#,
        r#"edgeMode="none""#,
        r#"preserveAlpha="true""#,
        r#"edgeMode="wrap" preserveAlpha="true""#,
        r#"bias="0.25""#,
        r#"targetX="0" targetY="15""#,
    ] {
        assert_eq!(run(more, &bomb(64, &conv(more))), DRAWN, "{more}");
    }
    // 細長い核（256 × 1・1 × 256）
    assert_eq!(run("256 × 1", &bomb(64, &shaped("256 1", ""))), DRAWN);
    assert_eq!(run("1 × 256", &bomb(64, &shaped("1 256", r#"edgeMode="wrap""#))), DRAWN);
    // 拡大した群の下（核は局所の画素で数える）・回した群の下（局所の面）
    let under = |t: &str| {
        svg(
            64,
            &format!(
                r##"<filter id="f" {region}>{}</filter><g transform="{t}"><rect width="2" height="2" fill="#c08040" filter="url(#f)"/></g>"##,
                conv("")
            ),
        )
    };
    assert_eq!(run("scale 1e3", &under("scale(1e3)")), DRAWN);
    assert_eq!(run("rotate", &under("translate(20 9) rotate(30) scale(9)")), DRAWN);
    // 核を作らないもの。面積が上限を超える・数が合わないものは計画の幾何が透明と決め、計画は描く項目を作らない。
    // あふれうる値・非正規数の divisor は計画が核を作るときに決まり、中身は描いて結果が透明
    let big = vec!["1"; 200 * 200].join(" ");
    for (name, prim, seen) in [
        ("order 200", format!(r#"<feConvolveMatrix order="200" kernelMatrix="{big}"/>"#), Seen::Skipped),
        ("order 17", shaped("17", ""), Seen::Skipped),
        ("count", shaped("15", ""), Seen::Skipped),
        (
            "3e38",
            r#"<feConvolveMatrix kernelMatrix="3e38 3e38 3e38 3e38 3e38 3e38 3e38 3e38 3e38"/>"#.to_string(),
            BLANK,
        ),
        ("divisor 1e-40", conv(r#"divisor="1e-40""#), BLANK),
    ] {
        assert_eq!(run(name, &bomb(64, &prim)), seen, "{name}");
    }
    // 連ね：短いものは描き、長いものは描く段の手間で断る
    assert_eq!(run("conv × 3", &bomb(64, &conv("").repeat(3))), DRAWN);
    let mixed = format!("{}{}", conv(r#"edgeMode="wrap""#), conv(r#"preserveAlpha="true""#));
    assert_eq!(run("wrap・keep × 2", &bomb(64, &mixed.repeat(2))), DRAWN);
    assert_eq!(run("conv × 60", &bomb(256, &conv("").repeat(60))), Seen::Refused(Stage::Render, Resource::Work));
    assert_eq!(run("conv × 3000", &bomb(256, &conv("").repeat(3000))), Seen::Refused(Stage::Render, Resource::Work));
}

/// url の filter と CSS の関数（色とぼかし）を交互に長く並べても、見積もりの内で描く（url のあとの CSS の型紙はその使いの末に、
/// 並びの頭の色の関数は次の url の頭に畳む：使い 1 つのプリミティブの置き場は filter の要素の型紙と 2 つの CSS の型紙の和。
/// ADR-207 (8)(17)。E1a の 3 回目のレビュー）。
#[test]
fn long_lists_with_folded_css_functions_are_drawn() {
    for n in [1usize, 8, 40] {
        let list: String = (0..n).map(|_| "url(#f) invert(0.1) blur(0.5px) contrast(1.1) ").collect();
        let body = format!(
            r##"<filter id="f" x="0" y="0" width="1" height="1"><feColorMatrix type="saturate" values="0.9"/><feOffset dx="0"/></filter><rect width="8" height="8" fill="#c08040" style="filter: grayscale(0.2) sepia(0.1) {list}"/>"##
        );
        assert_eq!(run(&format!("list {n}"), &svg(8, &body)), DRAWN, "{n}");
    }
}

// ---- feDisplacementMap（M4 の単位 E2c） ----

/// 途方もない scale の feDisplacementMap：1 画素の手間は scale に依らない。読む箱は scale だけ広がるが、中身の層は中身の箱までなので、
/// 小さな中身なら描く（ずれた先に中身がなければ透明）。要る範囲いっぱいの中身は、描く段の手間の見積もりで断る。
#[test]
fn huge_displacements_stay_within_estimates() {
    let region = r#"filterUnits="userSpaceOnUse" x="-1e6" y="-1e6" width="2e6" height="2e6""#;
    let bomb = |w: u32, prims: &str| {
        svg(
            w,
            &format!(
                r##"<filter id="f" {region}>{prims}</filter><rect width="{w}" height="{w}" fill="#c08040" filter="url(#f)"/>"##
            ),
        )
    };
    let own = |scale: &str| {
        format!(
            r#"<feDisplacementMap in2="SourceGraphic" scale="{scale}" xChannelSelector="R" yChannelSelector="G" result="r"/>"#
        )
    };
    for scale in ["100", "-333.3", "1e39", "1e300"] {
        assert_eq!(run(scale, &bomb(256, &own(scale))), DRAWN, "{scale}");
    }
    for scale in ["1e4", "1e6", "8388608", "-1e9", "3e38"] {
        assert_eq!(run(scale, &bomb(256, &own(scale))), BLANK, "{scale}");
    }
    // ずれが 0 の地図（α がちょうど 0.5）・届かない地図
    let half =
        r#"<feFlood flood-opacity=".5" result="k"/><feDisplacementMap in="SourceGraphic" in2="k" scale="3e38"/>"#;
    assert_eq!(run("half", &bomb(64, half)), DRAWN);
    let far = r#"<feFlood x="-9e5" y="-9e5" width="1" height="1" result="k"/><feDisplacementMap in="SourceGraphic" in2="k" scale="30"/>"#;
    assert_eq!(run("far", &bomb(64, far)), DRAWN);
    // 拡大した群の下（f32 の外へ出る大きさは透明）・回した群の下（局所の面）
    let under = |t: &str, scale: &str| {
        svg(
            64,
            &format!(
                r##"<filter id="f" {region}>{}</filter><g transform="{t}"><rect width="7" height="7" fill="#c08040" filter="url(#f)"/></g>"##,
                own(scale)
            ),
        )
    };
    assert_eq!(run("scale 9", &under("scale(9)", "3")), DRAWN);
    assert_eq!(run("scale 9 1e38", &under("scale(9)", "1e38")), Seen::Skipped);
    assert_eq!(run("rotate", &under("translate(20 9) rotate(30) scale(5)", "3")), DRAWN);
    assert_eq!(run("rotate 1e6", &under("translate(20 9) rotate(30) scale(5)", "1e6")), BLANK);
    // 要る範囲いっぱいの中身
    let wide = |scale: &str| {
        svg(
            256,
            &format!(
                r##"<filter id="f" {region}>{}</filter><rect x="-1e6" y="-1e6" width="2e6" height="2e6" fill="#c08040" filter="url(#f)"/>"##,
                own(scale)
            ),
        )
    };
    assert_eq!(run("wide 100", &wide("100")), DRAWN);
    assert_eq!(run("wide 1e6", &wide("1e6")), Seen::Refused(Stage::Render, Resource::Work));
    // 連ね（途方もない scale の連ねは、途中の値の箱が広がって手間で断る）
    assert_eq!(run("disp × 3", &bomb(64, &own("9").repeat(3))), DRAWN);
    assert_eq!(run("disp 1e6 × 3", &bomb(64, &own("1e6").repeat(3))), Seen::Refused(Stage::Render, Resource::Work));
    assert_eq!(run("disp × 40", &bomb(256, &own("9").repeat(40))), DRAWN);
    assert_eq!(run("disp × 3000", &bomb(256, &own("9").repeat(3000))), Seen::Refused(Stage::Render, Resource::Work));
    // 入りの多い feMerge と並んでも、1 回の払いが中止の間隔を超えない（入りごとに払う。1 回目のレビュー）
    let merge = |n: usize| {
        let nodes = "<feMergeNode/>".repeat(n);
        svg(
            16,
            &format!(
                r##"<filter id="f"><feMerge result="k">{nodes}</feMerge><feDisplacementMap in="SourceGraphic" in2="k" scale="9"/></filter><rect width="8" height="8" fill="#08f" filter="url(#f)"/>"##
            ),
        )
    };
    assert_eq!(run("merge × 20000", &merge(20_000)), DRAWN);
}

// ---- 照明（M4 の単位 E2d） ----

/// 照明は中身の外も部分領域の全体を塗るので、±1e6 の領域でも手間は要る範囲（キャンバスと、連ねた段ごとの 1 画素の隣）に比例し、
/// 上限の内で描く（ADR-215）。長く連ねると描く段の手間の見積もりで断る。極端な値（f32 の端・面に触れる光源）でも描き、光源の
/// ないものは計画が描く項目を作らず、表を作れない値は透明。
#[test]
fn lighting_bombs_stay_within_estimates() {
    let region = r#"filterUnits="userSpaceOnUse" x="-1e6" y="-1e6" width="2e6" height="2e6""#;
    let bomb = |w: u32, prims: &str| {
        svg(
            w,
            &format!(
                r##"<filter id="f" {region}>{prims}</filter><rect width="{w}" height="{w}" fill="#c08040" filter="url(#f)"/>"##
            ),
        )
    };
    let lit = |attrs: &str, light: &str| format!("<feSpecularLighting {attrs}>{light}</feSpecularLighting>");
    let far = r#"<feDistantLight azimuth="30" elevation="45"/>"#;
    // 鏡面のスポット（1 画素に冪を 2 つ）：キャンバスの真ん中を真上から照らす
    let one = |w: u32| {
        let h = w / 2;
        let spot = format!(
            r#"<feSpotLight x="{h}" y="{h}" z="{w}" pointsAtX="{h}" pointsAtY="{h}" specularExponent="2" limitingConeAngle="60"/>"#
        );
        lit(r#"surfaceScale=".5" specularExponent="2""#, &spot)
    };
    for w in [64, 1024] {
        assert_eq!(run(&format!("spot {w}"), &bomb(w, &one(w))), DRAWN, "{w}");
    }
    let touch = r#"<fePointLight x="20.5" y="20.5" z="1"/>"#;
    for (attrs, light) in [
        (r#"surfaceScale="3e38" specularConstant="3e38" specularExponent="128""#, far),
        (r#"surfaceScale="1e-45""#, far),
        ("", touch),
        ("", r#"<fePointLight x="1e19" y="-1e19" z="1e19"/>"#),
        ("", r#"<feDistantLight azimuth="3e38" elevation="1e30"/>"#),
    ] {
        let seen = run(attrs, &bomb(64, &lit(attrs, light)));
        assert!(matches!(seen, DRAWN | BLANK), "{attrs} {light}：{seen:?}");
    }
    assert_eq!(run("over", &bomb(64, &lit("", r#"<feSpotLight x="3e38" pointsAtX="-3e38"/>"#))), BLANK);
    assert_eq!(run("no light", &bomb(64, &lit("", ""))), Seen::Skipped);
    // 光源の子が多い形（初めの 1 つだけを使う）
    assert_eq!(run("many lights", &bomb(16, &lit("", &far.repeat(20_000)))), DRAWN);
    // 拡大・回した群の下と連ね
    let under = |t: &str| {
        svg(
            64,
            &format!(
                r##"<filter id="f" {region}>{}</filter><g transform="{t}"><rect width="2" height="2" filter="url(#f)"/></g>"##,
                one(4)
            ),
        )
    };
    assert_eq!(run("scale 1e3", &under("scale(1e3)")), DRAWN);
    assert_eq!(run("rotate", &under("translate(20 9) rotate(30) scale(9)")), DRAWN);
    assert_eq!(run("light × 20", &bomb(64, &one(64).repeat(20))), DRAWN);
    assert_eq!(run("light × 3000", &bomb(256, &one(256).repeat(3000))), Seen::Refused(Stage::Render, Resource::Work));
}

// ---- feTurbulence（M4 の単位 E2e） ----

/// 結果を元の絵の中に切る段（[`noise_bomb`]）。
const IN_SOURCE: &str = r#"<feComposite in2="SourceGraphic" operator="in"/>"#;
const FAR_REGION: &str = r#"filterUnits="userSpaceOnUse" x="-1e6" y="-1e6" width="2e6" height="2e6""#;

/// ±1e6 の領域の filter（`prims` の結果を元の絵の中に切る）をキャンバスいっぱいの矩形に掛けた文書。元の絵を読まない filter
/// だけの文書は描く項目を持たないので、切った結果で雑音が画素を描いたかを見る。
fn noise_bomb(w: u32, prims: &str) -> String {
    svg(
        w,
        &format!(
            r##"<filter id="f" {FAR_REGION}>{prims}{IN_SOURCE}</filter><rect width="{w}" height="{w}" filter="url(#f)"/>"##
        ),
    )
}

fn noise(oct: &str, more: &str) -> String {
    format!(r#"<feTurbulence baseFrequency=".05" numOctaves="{oct}" {more}/>"#)
}

/// feTurbulence：1 画素の手間はオクターブの数に比例し、9 で頭打ち。Kura の `render_budget_refuses_resource_bombs` の numOctaves
/// 4,000,000,000（±1e6 の領域。Kura は断る）は i32 の外なので 1 オクターブ、2,147,483,647 と 1,000 は 9 オクターブで、要る範囲は
/// キャンバスの分だけ（ADR-216）。あふれる周波数・逆の大きな変形は透明に描く。
#[test]
fn turbulence_octaves_stay_within_estimates() {
    for oct in ["4000000000", "2147483647", "1000", "9"] {
        assert_eq!(run(oct, &noise_bomb(256, &noise(oct, ""))), DRAWN, "{oct}");
    }
    // 1000² の 1,000 オクターブ（9 で頭打ち）も既定の上限の内
    assert_eq!(run("1000²", &noise_bomb(1000, &noise("1000", r#"type="fractalNoise""#))), DRAWN);
    // つなぎ目：タイルは ±1e6 の領域。キャンバスの中の小さな部分領域、キャンバスの外と空の部分領域
    assert_eq!(run("stitch", &noise_bomb(64, &noise("9", r#"stitchTiles="stitch""#))), DRAWN);
    let tile = |xywh: &str| noise_bomb(64, &noise("9", &format!(r#"stitchTiles="stitch" {xywh}"#)));
    assert_eq!(run("stitch 2", &tile(r#"x="3" y="5" width="2" height="2""#)), DRAWN);
    assert_eq!(run("stitch far", &tile(r#"width="1" height="1""#)), BLANK);
    assert_eq!(run("stitch 0", &tile(r#"x="3" y="5" width="0" height="9""#)), BLANK);
    // 拡大・回した群の下
    for t in ["scale(1e5)", "scale(1e-3)", "translate(20 9) rotate(30) scale(9)", "matrix(1e-30 0 0 1e-30 0 0)"] {
        let body = format!(
            r##"<filter id="f" {FAR_REGION}>{}{IN_SOURCE}</filter><g transform="{t}"><rect width="64" height="64" filter="url(#f)"/></g>"##,
            noise("9", "")
        );
        let seen = run(t, &svg(64, &body));
        assert!(matches!(seen, Seen::Drawn { .. } | Seen::Skipped), "{t}：{seen:?}");
    }
    // あふれる周波数・雑音のない形は透明
    for f in ["3e38", "1e38 3e38"] {
        let prim = format!(r#"<feTurbulence baseFrequency="{f}" numOctaves="9"/>"#);
        assert_eq!(run(f, &noise_bomb(64, &prim)), BLANK, "{f}");
    }
    assert_eq!(run("oct -1", &noise_bomb(64, &noise("-1", ""))), BLANK);
    assert_eq!(run("oct 0", &noise_bomb(64, &noise("0", ""))), BLANK);
}

/// 種の違う feTurbulence を多数並べた filter は、読まれないものは表の手間だけ、重ねたものは描く手間で数え、既定の上限を超えれば
/// 断る。filter を掛けた図形が多ければ、使いごとに表を作る手間と大きさも数える。
#[test]
fn many_turbulences_stay_within_estimates() {
    // 種の違う雑音を多数：最後の 1 つだけが読まれる（ほかは区域が空。表は計画が作る）
    let many: String = (0..2_000).map(|i| noise("1", &format!(r#"seed="{i}""#))).collect();
    assert_eq!(run("many", &noise_bomb(16, &many)), DRAWN);
    // 全部を feMerge で重ねる
    let merged = |n: usize| {
        let list: String = (0..n).map(|i| noise("9", &format!(r#"seed="{i}" result="r{i}""#))).collect();
        let nodes: String = (0..n).map(|i| format!(r#"<feMergeNode in="r{i}"/>"#)).collect();
        format!("{list}<feMerge>{nodes}</feMerge>")
    };
    assert_eq!(run("merge × 40", &noise_bomb(64, &merged(40))), DRAWN);
    assert_eq!(run("merge × 2000", &noise_bomb(1024, &merged(2_000))), Seen::Refused(Stage::Render, Resource::Work));
    // 使いごとに filter の表を作る：図形を多数
    let uses: String = (0..500)
        .map(|i| format!(r##"<rect x="{}" y="{}" width="2" height="2" filter="url(#g)"/>"##, i % 60, i / 60))
        .collect();
    let small = format!(r#"<filter id="g">{}{IN_SOURCE}</filter>{uses}"#, noise("3", ""));
    assert_eq!(run("uses × 500", &svg(64, &small)), DRAWN);
}
