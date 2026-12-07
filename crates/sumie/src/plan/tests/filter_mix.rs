//! 2 つの入りを重ねるプリミティブ（feComposite・feBlend）・feTile・feDropShadow・CSS の drop-shadow() を、読む → 木 → 計画 →
//! 描く の全体で Chrome 158 の出力と照らす（M4 の単位 E1b。ADR-208）。源の並びは filter_colors と同じ。

use super::filter_colors::{diff, ramp, row};
use super::*;

mod data;

/// データの本体の頭に置く決まったプリミティブ。
const PRE: [(&str, &str); 4] = [
    ("{fl}", r#"<feFlood flood-color="rgb(200,60,30)" flood-opacity="0.37" result="fl"/>"#),
    ("{fl2}", r#"<feFlood flood-color="rgb(40,180,220)" flood-opacity="0.61" result="fl2"/>"#),
    ("{bl}", r#"<feGaussianBlur in="SourceGraphic" stdDeviation="0.6 0" result="bl"/>"#),
    (
        "{ma}",
        r#"<feColorMatrix type="matrix" values="0.6 0.3 0.1 0 0.05  0.15 0.35 0.45 0 0.02  0.9 0.05 0.05 0 -0.1  0.1 0.1 0.1 0.7 0.05" in="SourceGraphic" result="a"/>"#,
    ),
];

fn body(b: &str) -> String {
    PRE.iter().fold(b.to_string(), |s, (k, v)| s.replace(k, v))
}

/// 源の並びに filter（空間 `space`・本体 `b`）を掛けた文書。
fn ramp_doc(space: &str, b: &str) -> String {
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"256\" height=\"4\"><defs><filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"256\" height=\"4\" color-interpolation-filters=\"{space}\">{}</filter></defs><g filter=\"url(#f)\">{}</g></svg>",
        body(b),
        ramp()
    )
}

/// 文書を描いた乗算済みの RGBA8 と大きさ。
fn draw(src: &str) -> (Vec<u8>, u32, u32) {
    let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
    let t = d.build(&crate::fuzzing::fuzz_resources(), &Never).unwrap();
    let plan = t.plan(&RenderOptions::DEFAULT, &Never).unwrap();
    let (w, h) = (plan.width, plan.height);
    let mut px = vec![0u8; (w * h * 4) as usize];
    plan.render(&mut PixmapMut::new(&mut px, w, h, (w * 4) as usize).unwrap(), &Never).unwrap();
    (px, w, h)
}

/// 48 × 32 の文書（中身 `inner`）の 3 行（y = 8・19・22）を 16 進で。
fn rows48(inner: &str) -> String {
    let (px, w, h) =
        draw(&format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"48\" height=\"32\">{inner}</svg>"));
    assert_eq!((w, h), (48, 32));
    [8usize, 19, 22]
        .iter()
        .flat_map(|&y| px[y * 48 * 4..(y + 1) * 48 * 4].to_vec())
        .map(|v| format!("{v:02x}"))
        .collect()
}

fn bytes(s: &str) -> Vec<u8> {
    (0..s.len() / 2).map(|i| u8::from_str_radix(s.get(i * 2..i * 2 + 2).unwrap(), 16).unwrap()).collect()
}

/// 成分の差の最大と、違う成分の数。
fn spread(got: &str, want: &str) -> (u8, usize) {
    let (a, b) = (bytes(got), bytes(want));
    assert_eq!(a.len(), b.len());
    let d: Vec<u8> = a.iter().zip(&b).map(|(x, y)| x.abs_diff(*y)).collect();
    (d.iter().copied().max().unwrap_or(0), d.iter().filter(|&&v| v > 0).count())
}

/// sRGB の 2 つの入り（決まった色・SourceGraphic・色の段の連鎖・SourceAlpha・区画。lowp と highp の両方の道）とタイル
/// （タイルを通した値を入りにした 2 つの入り・feMerge・影も）は Chrome と画素まで同じ。ただしタイルした決まった色を highp で
/// 重ねる所は、出力から決められない ±1 が 1 画素まで（既知の差。ADR-208 (6)(f)）。
#[test]
fn mixes_and_tiles_match_chrome() {
    let mut bad = Vec::new();
    for (space, b, want) in data::MIX.iter().chain(data::TILE) {
        let (n, head) = diff(&row(&ramp_doc(space, b)), want);
        let most = usize::from(b.contains("<feTile in=\"fl\""));
        if n > most || (n > 0 && spread(&row(&ramp_doc(space, b)), want).0 > 1) {
            bad.push(format!("{space} {b}：{n} 画素 {head:?}"));
        }
    }
    for (space, b, px) in data::FLAT {
        let (n, head) = diff(&row(&ramp_doc(space, b)), &px.repeat(86));
        if n > 0 {
            bad.push(format!("{space} {b}：{n} 画素 {head:?}"));
        }
    }
    assert!(bad.is_empty(), "Chrome と違う：\n{}", bad.join("\n"));
}

/// linearRGB は Chrome の変換の近似で成分が違う：この 12 行で ±3 まで（既知の差。ADR-208 (6)(b) の ±1〜4 はほかの照らしも
/// 含む幅）。
#[test]
fn linear_mixes_are_near_chrome() {
    let mut bad = Vec::new();
    for (space, b, want) in data::LINEAR {
        let (worst, n) = spread(&row(&ramp_doc(space, b)), want);
        if worst > 3 {
            bad.push(format!("{b}：最大 {worst}・{n} 成分"));
        }
    }
    assert!(bad.is_empty(), "Chrome から離れた：\n{}", bad.join("\n"));
}

/// feDropShadow の端数のずらし（双線形）とぼかし：.5 ちょうどの所の ±1（Chrome は軸で丸めの向きが違い、出力から決められない。
/// 1 つの画素の 4 成分まで）のほかは Chrome と同じ。CSS の drop-shadow() も同じ（ずらしは要素の座標で下へ丸める）。拡大 1.5 倍
/// の局所の面は縦のずらしが 1.5 画素で .5 ちょうどの所が並び、±1 が 16 成分まで（既知の差。ADR-208）。回した群は局所の面の
/// 最後の写しの差（ADR-198 (4)(a)。色の段のない url の filter と同じ）で最大 8・42 成分まで。linearRGB の url の filter の
/// あとに畳んだ drop-shadow() の色は、Chrome と同じく空間で直さずに linearRGB の値として使う（ADR-208 (3)）。
#[test]
fn drop_shadows_match_chrome() {
    let mut bad = Vec::new();
    for ((dx, dy, sd, fo, io), want) in data::SHADOW {
        let inner = format!(
            "<defs><filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"48\" height=\"32\" color-interpolation-filters=\"sRGB\"><feDropShadow dx=\"{dx}\" dy=\"{dy}\" stdDeviation=\"{sd}\" flood-color=\"rgb(20,40,220)\" flood-opacity=\"{fo}\"/></filter></defs><g filter=\"url(#f)\"><rect x=\"12\" y=\"8\" width=\"14\" height=\"11\" fill=\"rgb(200,60,30)\" fill-opacity=\"{io}\"/></g>"
        );
        let (worst, n) = spread(&rows48(&inner), want);
        if worst > 1 || n > 4 {
            bad.push(format!("({dx}, {dy}, {sd}, {fo}, {io})：最大 {worst}・{n} 成分"));
        }
    }
    for (inner, want) in data::CSS_SHADOW {
        let (worst, n) = spread(&rows48(inner), want);
        let (w_most, most) = if inner.contains("rotate(") {
            (8, 42)
        } else if inner.contains("scale(1.5)") {
            (1, 16)
        } else {
            (1, 0)
        };
        if worst > w_most || n > most {
            bad.push(format!("{inner}：最大 {worst}・{n} 成分"));
        }
    }
    assert!(bad.is_empty(), "Chrome と違う：\n{}", bad.join("\n"));
}

/// 乗算済みの 1 画素を、PNG に書くときの乗算を外す式（(p·255 + a/2)/a）と掛け直す式（(c·a + 127)/255）で往復させる。
fn png_round_trip(p: &[u8]) -> [u8; 4] {
    let a = u32::from(p[3]);
    let c = |v: u8| {
        if a == 0 {
            return 0;
        }
        let d = ((u32::from(v) * 255 + a / 2) / a).min(255);
        ((d * a + 127) / 255) as u8
    };
    [c(p[0]), c(p[1]), c(p[2]), p[3]]
}

/// 64 × 16 のタイルの源：1 画素の列 64 本（不透明。源の画素は Chrome と同じ）。
fn tile_src() -> String {
    (0..64u32)
        .map(|x| {
            format!(
                "<rect x=\"{x}\" y=\"0\" width=\"1\" height=\"16\" fill=\"rgb({},{},{})\"/>",
                (x * 37) % 256,
                (x * 91 + 40) % 256,
                (x * 53 + 90) % 256
            )
        })
        .collect()
}

/// feTile の入力の部分領域が filter の領域からはみ出すもの（Chrome は内へ丸めた矩形を領域で切らずに周期にし、領域の外の所は
/// 透明のまま周期に入る）と、入りが色の段の連鎖か空間を直す値のもの（Chrome は入りをタイルの空間の 8 ビットに置いてから
/// 折り返す）は Chrome と画素まで同じ。linearRGB の 2 つの入りと、タイルのあとの linearRGB の連鎖は ±1 まで（ADR-208 (6)(b)）。
#[test]
fn tile_regions_match_chrome() {
    let src = tile_src();
    let mut bad = Vec::new();
    for (inner, want) in data::TILE_REGION {
        let (px, w, h) = draw(&format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"64\" height=\"16\">{}</svg>",
            inner.replace("{src}", &src)
        ));
        assert_eq!((w, h), (64, 16));
        // Chrome の値は乗算を外した PNG から読んで掛け直したものなので、sumie の値も同じ往復を通して比べる
        let got: String = [0usize, 3, 5, 9, 12, 14]
            .iter()
            .flat_map(|&y| px[y * 64 * 4..(y + 1) * 64 * 4].chunks(4).flat_map(png_round_trip).collect::<Vec<u8>>())
            .map(|v| format!("{v:02x}"))
            .collect();
        let (worst, n) = spread(&got, want);
        if worst > u8::from(inner.contains("linearRGB")) {
            bad.push(format!("{inner}：最大 {worst}・{n} 成分"));
        }
    }
    assert!(bad.is_empty(), "Chrome と違う：\n{}", bad.join("\n"));
}

/// 80 × 40 の文書（中身 `inner`）の 6 行（y = 5・9・10・17・18・31）を、PNG の往復を通して 16 進で。
fn rows80(inner: &str) -> String {
    let (px, w, h) =
        draw(&format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"80\" height=\"40\">{inner}</svg>"));
    assert_eq!((w, h), (80, 40));
    [5usize, 9, 10, 17, 18, 31]
        .iter()
        .flat_map(|&y| px[y * 80 * 4..(y + 1) * 80 * 4].chunks(4).flat_map(png_round_trip).collect::<Vec<u8>>())
        .map(|v| format!("{v:02x}"))
        .collect()
}

/// σ が素通しの境の未満の feDropShadow の端数のずらしで、入りが決まった色が元の値（ずらし・feMerge の 1 つ・素通しのぼかし・
/// 色の段の連鎖を通したものも。linearRGB も）・タイルを通した値・透明を塗る色の段の連鎖のものは、Chrome と同じく元の画素ごとの
/// 影を 16 段の重みで引いて切り捨てる形で、画素まで同じ（ADR-208 (2)(g)。f32 の重みの双線形では最大 5）。部分領域が折り返す
/// 矩形の内に収まる feTile はタイルでない値として読み（ADR-208 (4)(e)）、区画（2 つの入りの結果）の入りは f32 の重みのまま。
#[test]
fn flat_shadows_match_chrome() {
    let mut bad = Vec::new();
    for (inner, want) in data::FLAT_SHADOW {
        let (worst, n) = spread(&rows80(inner), want);
        if worst > 0 {
            bad.push(format!("{inner}：最大 {worst}・{n} 成分"));
        }
    }
    assert!(bad.is_empty(), "Chrome と違う：\n{}", bad.join("\n"));
}

/// filter の領域の内に収まるタイルは、Chrome と同じく入りの色の段の連鎖（元は決まった色・透明・SourceGraphic・SourceAlpha・
/// 区画。タイルと別の空間の連鎖も）を 8 ビットに置かずに f32 のまま折り返す（ADR-208 (4)(c)）：それを読む 1 つの入りの段
/// （色の段・ずらし・ぼかし・feMerge・影）と最後の写し、feComposite の in・linearRGB の multiply は画素まで同じ。
#[test]
fn chain_tiles_match_chrome() {
    let mut bad = Vec::new();
    for (inner, want) in data::CHAIN_TILE {
        let (worst, n) = spread(&rows80(inner), want);
        if worst > 0 {
            bad.push(format!("{inner}：最大 {worst}・{n} 成分"));
        }
    }
    assert!(bad.is_empty(), "Chrome と違う：\n{}", bad.join("\n"));
}

/// 同じ値を 2 つの入りで重ねる段（sRGB の multiply・xor・in2 にした color-dodge、linearRGB の lighter・arithmetic・screen）・
/// もう 1 度タイルする段・別の空間の決まった色の連鎖の素通しの影は ±2 まで（既知の差。ADR-208 (6)(i)）。
#[test]
fn chain_tile_mixes_are_near_chrome() {
    let mut bad = Vec::new();
    for (inner, want) in data::CHAIN_TILE_NEAR {
        let (worst, n) = spread(&rows80(inner), want);
        if worst > 2 {
            bad.push(format!("{inner}：最大 {worst}・{n} 成分"));
        }
    }
    assert!(bad.is_empty(), "Chrome から離れた：\n{}", bad.join("\n"));
}

/// タイルが入りを 8 ビットに置くかは、タイルの矩形（入力の部分領域を内へ丸めた画素の矩形）が filter の領域の画素の矩形から
/// はみ出すかで決まり、Chrome の境の要る範囲（キャンバスから戻したもの ∩ 部分領域）が折り返す矩形に収まるタイルは、それより
/// 先に何も折り返さないタイルとして入りを通す（ADR-208 (4)(c)(e)）：内と外 × 入りの元 × 空間の組と、はみ出すが何も折り返さない形・
/// キャンバスの外で初めて折り返す形とその対照が Chrome と画素まで同じ。
#[test]
fn tile_spills_match_chrome() {
    let mut bad = Vec::new();
    for (inner, want) in data::TILE_SPILL {
        let (worst, n) = spread(&rows80(inner), want);
        if worst > 0 {
            bad.push(format!("{inner}：最大 {worst}・{n} 成分"));
        }
    }
    assert!(bad.is_empty(), "Chrome と違う：\n{}", bad.join("\n"));
}

/// 何も折り返さない feTile の部分領域：入りが SourceAlpha か dx 0 の feOffset を通した SourceGraphic のもの・タイルの空間が
/// linearRGB のものは、最後の結果でも部分領域を広げた読み手でも Chrome と同じく部分領域で切り、画素まで同じ。sRGB のタイルで
/// SourceGraphic を直に入りにしたものは、既定の部分領域で同じ位置だけを読む読み手の形が同じ。SourceGraphic のタイルを読む
/// タイルのうち、どちらかが linearRGB のものと間に feMerge か dx 0 の feOffset を挟むものも、Chrome と同じく部分領域で切る
/// （ADR-208 (4)(e)・(6)(p)。E1b の 14 回目〜16 回目のレビュー）。
#[test]
fn source_tiles_match_chrome() {
    let mut bad = Vec::new();
    for (inner, want) in data::TILE_SG {
        let (worst, n) = spread(&rows80(inner), want);
        if worst > 0 {
            bad.push(format!("{inner}：最大 {worst}・{n} 成分"));
        }
    }
    assert!(bad.is_empty(), "Chrome と違う：\n{}", bad.join("\n"));
}

/// sRGB のタイルで SourceGraphic を直に（または sRGB の何も折り返さないタイルだけを経て）入りにした何も折り返さない feTile は、
/// どの読み手でも仕様どおり部分領域で切る（Chrome は切らない。ユーザーの判断で寄せない既知の差 ADR-208 (6)(p)）：最後の結果・
/// 2 つの入り・ぼかし・影・ずらし・そのタイルを読む feTile・部分領域を filter の領域に広げた読み手と、linearRGB の filter の中の
/// sRGB のタイルと、既定の部分領域のタイルか部分領域を書いたタイルを読むタイルが、同じ部分領域を書いた feOffset に替えた文書と
/// 画素まで同じで、最後の結果は部分領域の外が透明。
#[test]
fn source_tiles_clip_to_subregion() {
    let doc = |space: &str, head: &str, tail: &str| {
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"80\" height=\"40\"><defs><filter id=\"f\" \
             filterUnits=\"userSpaceOnUse\" x=\"3\" y=\"4\" width=\"70\" height=\"32\" \
             color-interpolation-filters=\"{space}\">{head}{tail}</filter></defs><g filter=\"url(#f)\"><rect x=\"6\" y=\"6\" \
             width=\"29\" height=\"20\" fill=\"rgb(200,60,30)\" fill-opacity=\"0.8\"/><rect x=\"35\" y=\"14\" width=\"30\" \
             height=\"20\" fill=\"rgb(40,180,90)\" fill-opacity=\"0.6\"/></g></svg>"
        )
    };
    let tile = "<feTile in=\"SourceGraphic\" x=\"10\" y=\"9\" width=\"30\" height=\"12\" color-interpolation-filters=\"sRGB\" \
                result=\"t\"/>";
    let off = "<feOffset in=\"SourceGraphic\" dx=\"0\" x=\"10\" y=\"9\" width=\"30\" height=\"12\" \
               color-interpolation-filters=\"sRGB\" result=\"t\"/>";
    let wide = "x=\"3\" y=\"4\" width=\"70\" height=\"32\"";
    let flood = "<feFlood flood-color=\"rgb(120,90,60)\" flood-opacity=\"0.55\" result=\"b\"/>";
    let tails = [
        String::new(),
        format!("{flood}<feBlend in=\"t\" in2=\"b\" mode=\"normal\"/>"),
        format!("{flood}<feComposite in=\"t\" in2=\"b\" operator=\"over\"/>"),
        format!("{flood}<feMerge><feMergeNode in=\"b\"/><feMergeNode in=\"t\"/></feMerge>"),
        "<feGaussianBlur in=\"t\" stdDeviation=\"1\"/>".to_string(),
        "<feDropShadow in=\"t\" dx=\"2\" dy=\"1\" stdDeviation=\"0\" flood-color=\"rgb(20,40,220)\" flood-opacity=\"0.7\"/>"
            .to_string(),
        "<feDropShadow in=\"t\" dx=\"2\" dy=\"1\" stdDeviation=\"1\" flood-color=\"rgb(20,40,220)\" flood-opacity=\"0.7\"/>"
            .to_string(),
        "<feOffset in=\"t\" dx=\"3\" dy=\"2\"/>".to_string(),
        format!("<feTile in=\"t\" {wide}/>"),
        format!("<feOffset in=\"t\" dx=\"0\" {wide}/>"),
        format!("<feColorMatrix in=\"t\" type=\"saturate\" values=\"0.5\" {wide}/>"),
        format!("<feMerge {wide}><feMergeNode in=\"t\"/></feMerge>"),
    ];
    let mut bad = Vec::new();
    // SourceGraphic のタイル（既定の部分領域・部分領域 10,9,30,12）を読むタイルと、同じ部分領域を書いた feOffset
    let chain = "<feTile in=\"SourceGraphic\" result=\"m\"/><feTile in=\"m\" x=\"10\" y=\"9\" width=\"30\" height=\"12\" \
                 result=\"t\"/>";
    let chain2 = "<feTile in=\"SourceGraphic\" x=\"10\" y=\"9\" width=\"30\" height=\"12\" result=\"m\"/><feTile in=\"m\" \
                  x=\"15\" y=\"11\" width=\"20\" height=\"8\" result=\"t\"/>";
    let off2 = "<feOffset in=\"SourceGraphic\" dx=\"0\" x=\"15\" y=\"11\" width=\"20\" height=\"8\" result=\"t\"/>";
    let cases = tails
        .iter()
        .map(|t| ("sRGB", tile, off, t.as_str()))
        .chain([("linearRGB", tile, off, ""), ("linearRGB", tile, off, tails[1].as_str())])
        .chain([("sRGB", chain, off, ""), ("sRGB", chain, off, tails[1].as_str())])
        .chain([("sRGB", chain2, off2, ""), ("sRGB", chain2, off2, tails[1].as_str())]);
    for (space, head, base, tail) in cases {
        let (got, w, h) = draw(&doc(space, head, tail));
        let (want, ..) = draw(&doc(space, base, tail));
        let n = got.chunks(4).zip(want.chunks(4)).filter(|(a, b)| a != b).count();
        if n > 0 {
            bad.push(format!("{space} {head} {tail}：{n} 画素"));
        }
        if tail.is_empty() && head == tile {
            let (w, h) = (w as usize, h as usize);
            let outside = (0..w * h)
                .filter(|&i| !(10..40).contains(&(i % w)) || !(9..21).contains(&(i / w)))
                .filter(|&i| got[i * 4 + 3] != 0)
                .count();
            if outside > 0 {
                bad.push(format!("最後の結果の部分領域の外：{outside} 画素"));
            }
            let inside = (0..w * h).filter(|&i| got[i * 4 + 3] != 0).count();
            assert!(inside > 0, "部分領域の内が空");
        }
    }
    assert!(bad.is_empty(), "部分領域で切らない：\n{}", bad.join("\n"));
}

/// 文書 `doc` の中ほどの行（縦長なら列）の 3 画素ごと（PNG の往復のあと）。
fn mid_line(doc: &str) -> String {
    let (px, w, h) = draw(doc);
    let (w, h) = (w as usize, h as usize);
    let at = |x: usize, y: usize| png_round_trip(&px[(y * w + x) * 4..(y * w + x) * 4 + 4]);
    let line: Vec<[u8; 4]> = if w >= h {
        (0..w).step_by(3).map(|x| at(x, h / 2)).collect()
    } else {
        (0..h).step_by(3).map(|y| at(w / 2, y)).collect()
    };
    line.iter().flatten().map(|v| format!("{v:02x}")).collect()
}

/// 何も折り返さないタイルは、Chrome の境の要る範囲（ぼかしは ⌈3σ⌉、feOffset と影は端数を含めたずらしだけ、局所の面は写した
/// 外接矩形のまま）で決まり、入りを 8 ビットに置くかはぼかした入りの影の側を除いた境で決まる（ADR-208 (4)(c)(e)。E1b の
/// 6 回目〜8 回目のレビュー）：はみ出すタイルを別の空間のぼかし（σ 0.05〜3。入れ子の filter と url の filter のあとの CSS の
/// blur() も）・端数の feOffset・σ 0 と σ > 0 の影・回した局所の面で読む境の両側の形と、影の側だけが半透明の feFlood の外まで
/// 折り返す feDropShadow（影の側は折り返し、重ねる入りは置かない）が Chrome と画素まで同じ。
#[test]
fn tile_bounds_match_chrome() {
    let mut bad = Vec::new();
    for (doc, want) in data::TILE_BOUND {
        let (worst, n) = spread(&mid_line(doc), want);
        if worst > 0 {
            bad.push(format!("{doc}：最大 {worst}・{n} 成分"));
        }
    }
    assert!(bad.is_empty(), "Chrome と違う：\n{}", bad.join("\n"));
}

/// 影の側（ぼかした入りの feDropShadow）だけが折り返すタイルを、重ねる入り・feMerge の 2 つ目からの入り・2 つの入り・σ 0 の
/// 影は、Chrome と同じく何も折り返さない値として入りの値のまま読む（タイルを通した値の highp や 16 段の重みの影にしない。
/// ADR-208 (4)(c)。E1b の 9 回目のレビュー）。値の空間と違う空間の、値を通すだけのプリミティブ（feOffset・入り 1 つの
/// feMerge・素通しのぼかし・feTile）を通った値は、同じ空間の読み手も空間を直す値として highp で読む（ADR-208 (1)(e)。10 回目の
/// レビュー）：y = 0 と y = 10 の行のすべての画素が Chrome と画素まで同じ。
#[test]
fn tile_reads_match_chrome() {
    let mut bad = Vec::new();
    for (doc, want) in data::TILE_READ.iter().chain(data::CROSS_READ) {
        let (worst, n) = spread(&two_rows(doc), want);
        if worst > 0 {
            bad.push(format!("{doc}：最大 {worst}・{n} 成分"));
        }
    }
    assert!(bad.is_empty(), "Chrome と違う：\n{}", bad.join("\n"));
}

/// 値の空間と違う空間の feOffset を通った値（決まった色・SourceGraphic・ぼかしの区画）は、Chrome が変換の近似で往復させる
/// ので、.5 ちょうどに近い所で ±1 になる（sumie は往復させない。既知の差 ADR-208 (6)(b)。E1b の 11 回目と 12 回目の
/// レビュー）：最後の写し・feComposite の in・lighter・feBlend の difference と saturation・σ 0 の影・σ 1 の影の重ねで ±1 まで、
/// 違う成分は形ごとの今の数まで（通った印が効かずに lowp に戻ると、最大は 1 のままでも数が増える）。
#[test]
fn cross_reads_are_near_chrome() {
    let mut bad = Vec::new();
    for (doc, want, most) in data::CROSS_NEAR {
        let (worst, n) = spread(&two_rows(doc), want);
        if worst > 1 || n > *most {
            bad.push(format!("{doc}：最大 {worst}・{n} 成分（{most} まで）"));
        }
    }
    assert!(bad.is_empty(), "Chrome から離れた：\n{}", bad.join("\n"));
}

/// highp の feBlend の α は、演算ごとの f32 の式（積和は 1 度だけ丸める）を偶数へ丸める（ADR-208 (1)(c)。E1b の 12 回目の
/// レビュー）：0〜255 の α の段（SourceGraphic・SourceAlpha）と決まった色を両方の順で重ねた形（hue・soft-light・multiply・
/// screen・normal。α·255 が .5 ちょうどに近い所と上が透明な所も）の y = 0 と y = 2 の行が Chrome と画素まで同じ。
#[test]
fn blend_alphas_match_chrome() {
    let mut bad = Vec::new();
    for (op, a, b, mode, want) in data::BLEND_ALPHA {
        let (worst, n) = spread(&two_rows(&alpha_ramp(op, a, b, mode)), want);
        if worst > 0 {
            bad.push(format!("{op} {a} {b} {mode}：最大 {worst}・{n} 成分"));
        }
    }
    assert!(bad.is_empty(), "Chrome と違う：\n{}", bad.join("\n"));
}

/// 256 × 4 の α の段：x = k の 1 画素幅の矩形（rgb(200,60,30)・fill-opacity k/255）を、決まった色 rgb(120,90,60)（不透明度
/// `op`・result "b"）と feBlend（`a`・`b2`・`mode`）で重ねる。
fn alpha_ramp(op: &str, a: &str, b2: &str, mode: &str) -> String {
    let rects: String = (0..256)
        .map(|k| {
            format!(
                "<rect x=\"{k}\" y=\"0\" width=\"1\" height=\"4\" fill=\"rgb(200,60,30)\" fill-opacity=\"{:.6}\"/>",
                f64::from(k) / 255.0
            )
        })
        .collect();
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"256\" height=\"4\" viewBox=\"0 0 256 4\"><defs><filter id=\"f\" \
         filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"256\" height=\"4\" color-interpolation-filters=\"sRGB\">\
         <feFlood flood-color=\"rgb(120,90,60)\" flood-opacity=\"{op}\" result=\"b\"/><feBlend in=\"{a}\" in2=\"{b2}\" \
         mode=\"{mode}\"/></filter></defs><g filter=\"url(#f)\">{rects}</g></svg>"
    )
}

/// 横長の文書の y = 0 と真ん中の行のすべての画素（[`png_round_trip`] したもの）の 16 進。
fn two_rows(doc: &str) -> String {
    let (px, w, h) = draw(doc);
    let (w, h) = (w as usize, h as usize);
    [0, h / 2]
        .iter()
        .flat_map(|&y| (0..w).map(move |x| (y * w + x) * 4))
        .flat_map(|i| png_round_trip(&px[i..i + 4]))
        .map(|v| format!("{v:02x}"))
        .collect()
}

/// タイルした feFlood を入りにした σ 0 の feDropShadow の影と入りの重ね：Chrome と同じく入りを feMerge と同じく丸めずに読み、
/// 255 倍の f32 で足して丸める形で、32 の色の組の (10, 10) が画素まで同じ（.5 ちょうどになる組も。ADR-208 (2)(e)）。
#[test]
fn tile_merges_match_chrome() {
    let mut bad = Vec::new();
    for (inner, want) in data::TILE_MERGE {
        let (px, w, h) =
            draw(&format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"20\" height=\"20\">{inner}</svg>"));
        assert_eq!((w, h), (20, 20));
        let at = (10 * 20 + 10) * 4;
        let got: String = png_round_trip(&px[at..at + 4]).iter().map(|v| format!("{v:02x}")).collect();
        if got != *want {
            bad.push(format!("{inner}：{got} ≠ {want}"));
        }
    }
    assert!(bad.is_empty(), "Chrome と違う：\n{}", bad.join("\n"));
}

/// feDropShadow の壊れた値（Chrome で同じ絵になる組）：stdDeviation の壊れた値は既定の 2 2、負の軸は 0、両方 0（と Chrome で
/// 0 と同じ小さな σ）はぼかさない。dx・dy の壊れた値と書かないものは既定の 2。
#[test]
fn drop_shadow_defaults_follow_chrome() {
    let doc = |ds: &str| {
        draw(&format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"48\" height=\"28\"><defs><filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"48\" height=\"28\" color-interpolation-filters=\"sRGB\">{ds}</filter></defs><g filter=\"url(#f)\"><rect x=\"12\" y=\"8\" width=\"16\" height=\"10\" fill=\"rgb(200,60,30)\" fill-opacity=\"0.8\"/><rect x=\"20\" y=\"12\" width=\"10\" height=\"9\" fill=\"rgb(30,160,90)\" fill-opacity=\"0.6\"/></g></svg>"
        ))
        .0
    };
    let sd = |s: &str| {
        doc(&format!("<feDropShadow dx=\"3\" dy=\"2\" {s} flood-color=\"rgb(20,40,220)\" flood-opacity=\"0.7\"/>"))
    };
    let groups: [&[&str]; 4] = [
        &["stdDeviation=\"2\"", "", "stdDeviation=\"x\"", "stdDeviation=\"2 x\"", "stdDeviation=\"1 2 3\""],
        &[
            "stdDeviation=\"0\"",
            "stdDeviation=\"-1\"",
            "stdDeviation=\"0.01\"",
            "stdDeviation=\"0.05\"",
            "stdDeviation=\"0 0\"",
            "stdDeviation=\"-1 -1\"",
        ],
        &["stdDeviation=\"0 2\"", "stdDeviation=\"-1 2\""],
        &["stdDeviation=\"2 -1\"", "stdDeviation=\"2 0\""],
    ];
    let heads: Vec<Vec<u8>> = groups.iter().map(|g| sd(g[0])).collect();
    for (g, head) in groups.iter().zip(&heads) {
        for s in g.iter().skip(1) {
            assert!(sd(s) == *head, "{s} が {} と違う", g[0]);
        }
    }
    for i in 0..heads.len() {
        for j in i + 1..heads.len() {
            assert!(heads[i] != heads[j], "{} と {} が同じ", groups[i][0], groups[j][0]);
        }
    }
    let dx = |a: &str| {
        doc(&format!("<feDropShadow {a} stdDeviation=\"1.5\" flood-color=\"rgb(20,40,220)\" flood-opacity=\"0.7\"/>"))
    };
    let two = dx("dx=\"2\" dy=\"3\"");
    assert!(dx("dx=\"x\" dy=\"3\"") == two);
    assert!(dx("dy=\"3\"") == two);
    assert!(dx("dx=\"2.5\" dy=\"3\"") != two);
}

/// 源の並びを y = 4 から高さ 6 に置いた 256 × 16 の文書に filter（空間 `space`・本体 `b`）を掛けて描き、7 行（y = 2・5・7・9・
/// 10・11・13）の 3 画素おきを 16 進で。
fn shadow_rows(space: &str, b: &str) -> String {
    let src = ramp().replace("y=\"0\" width=\"1\" height=\"4\"", "y=\"4\" width=\"1\" height=\"6\"");
    let (px, w, h) = draw(&format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"256\" height=\"16\"><defs><filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"256\" height=\"16\" color-interpolation-filters=\"{space}\">{}</filter></defs><g filter=\"url(#f)\">{src}</g></svg>",
        body(b)
    ));
    assert_eq!((w, h), (256, 16));
    [2usize, 5, 7, 9, 10, 11, 13]
        .iter()
        .flat_map(|&y| (0..256usize).step_by(3).map(move |x| (y * 256 + x) * 4))
        .flat_map(|i| px[i..i + 4].to_vec())
        .map(|v| format!("{v:02x}"))
        .collect()
}

/// 透明を塗る色の段の連鎖（`{ma}`）を入りにした feDropShadow：σ が 0 なら Chrome と同じく、丸めない α に丸めない影の色を
/// 掛ける（highp。8 ビットに丸める形は 256 × 16 の絵の全体で sRGB の 368 画素が ±1、linearRGB の 366 画素が ±2〜8）。
/// linearRGB は Chrome の highp の影と変換の近似で ±5 まで違う（既知の差。ADR-208 (6)(b)）。σ が 0 でない形の ±1 は、Chrome の
/// 分けた形（feGaussianBlur・feOffset・feComposite・feMerge）とも同じ所で違う、連鎖をぼかす所の差。
#[test]
fn chain_shadows_are_near_chrome() {
    // 空間と stdDeviation ごとの、成分の差の最大と違う成分の数の上限（照らした値）
    let most = |space: &str, sd: &str| match (space, sd) {
        ("sRGB", "0") => (1, 2),
        ("sRGB", _) => (1, 51),
        (_, "0") => (5, 82),
        _ => (5, 57),
    };
    let mut bad = Vec::new();
    for (space, sd, want) in data::CHAIN_SHADOW {
        let ds = format!(
            "{{ma}}<feDropShadow dx=\"3\" dy=\"2\" stdDeviation=\"{sd}\" flood-color=\"rgb(20,40,220)\" flood-opacity=\"0.7\"/>"
        );
        let ((worst, n), (w_most, n_most)) = (spread(&shadow_rows(space, &ds), want), most(space, sd));
        if worst > w_most || n > n_most {
            bad.push(format!("{space} {sd}：最大 {worst}・{n} 成分"));
        }
    }
    assert!(bad.is_empty(), "Chrome から離れた：\n{}", bad.join("\n"));
}

/// SourceGraphic・SourceAlpha を入りにした σ 0 の feDropShadow：sRGB は Chrome と画素まで同じ（SourceAlpha は highp。8 ビットに
/// 丸める形は全体で 278 画素が ±1）。linearRGB は Chrome の highp の影と変換の近似で ±9 まで違う（既知の差。ADR-208 (6)(b)）。
#[test]
fn source_shadows_are_near_chrome() {
    let mut bad = Vec::new();
    for (attr, space, want) in data::SOURCE_SHADOW {
        let ds = format!(
            "<feDropShadow {attr} dx=\"3\" dy=\"2\" stdDeviation=\"0\" flood-color=\"rgb(20,40,220)\" flood-opacity=\"0.7\"/>"
        );
        let (worst, n) = spread(&shadow_rows(space, &ds), want);
        let (w_most, n_most) = if *space == "sRGB" { (0, 0) } else { (9, 80) };
        if worst > w_most || n > n_most {
            bad.push(format!("{attr} {space}：最大 {worst}・{n} 成分"));
        }
    }
    assert!(bad.is_empty(), "Chrome から離れた：\n{}", bad.join("\n"));
}

/// 描く先の σ が両方の軸とも 0.03 未満のぼかしと feDropShadow は素通し（Chrome 158 と同じ。ユーザーの判断。ADR-207 (22)・
/// ADR-208 (8)）：0・負と同じ絵で、0.03 からぼかす。拡大・縮小の下は描く先の σ で見る。片方の軸だけ境の未満のぼかしと
/// feDropShadow がはみ出すタイルを読む形は Chrome と画素まで同じ（境の未満の軸は何も折り返さないタイルの決めの境を広げない）。
#[test]
fn small_sigmas_pass_through() {
    let src = ramp();
    let doc = |space: &str, tf: &str, b: &str| {
        draw(&format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"256\" height=\"4\"><defs><filter id=\"f\" x=\"-0.1\" y=\"-0.5\" width=\"1.2\" height=\"2\" color-interpolation-filters=\"{space}\">{}</filter></defs><g transform=\"{tf}\"><g filter=\"url(#f)\">{src}</g></g></svg>",
            body(b)
        ))
        .0
    };
    let blur = |sd: &str| format!("<feGaussianBlur stdDeviation=\"{sd}\"/>");
    let shadow = |sd: &str| {
        format!(
            "{{ma}}<feDropShadow dx=\"2\" dy=\"1\" stdDeviation=\"{sd}\" flood-color=\"rgb(20,40,220)\" flood-opacity=\"0.7\"/>"
        )
    };
    // （変形、素通しになる σ、ぼかす σ）
    let cases: [(&str, &[&str], &[&str]); 3] = [
        (
            "translate(0 0)",
            &["0.01", "0.02", "0.0299", "0.01 0", "0 0.02", "-1 0.02"],
            &["0.03", "0.031", "0.02 0.05", "0.05 0.02"],
        ),
        ("scale(2)", &["0.012"], &["0.015"]),
        ("scale(0.5)", &["0.04", "0.05"], &["0.07"]),
    ];
    for space in ["linearRGB", "sRGB"] {
        for (tf, pass, blurred) in cases {
            for (k, make) in [&blur as &dyn Fn(&str) -> String, &shadow].into_iter().enumerate() {
                let zero = doc(space, tf, &make("0"));
                for sd in pass {
                    assert!(doc(space, tf, &make(sd)) == zero, "{space} {tf} {}：素通しでない", make(sd));
                }
                // sRGB の小さな σ のぼかしは箱の幅が 0 で、8 ビットに置いても絵が変わらない
                if k == 0 && space == "sRGB" {
                    continue;
                }
                for sd in blurred {
                    assert!(doc(space, tf, &make(sd)) != zero, "{space} {tf} {}：ぼかさない", make(sd));
                }
            }
        }
    }
    // 片方の軸だけ境の未満の σ は、何も折り返さないタイルを決める Chrome の境を広げない（7 回目のレビュー）
    for (d, want) in data::TILE_BOUND_SMALL {
        let (worst, n) = spread(&mid_line(d), want);
        assert!(worst == 0, "{d}：Chrome と違う（最大 {worst}・{n} 成分）");
    }
}
