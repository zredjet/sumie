//! `gen-heavy`：重い入力を作る（architecture.md §10 の表。引数は §10 に書いた値。ADR-19・ADR-35 (2)）。
//!
//! `gen-heavy [--out local/heavy]`：種と引数を固定して作り、`index.jsonl`（道・出どころ・範囲・バイト数・BLAKE3・引数）を
//! 書く。作るものは決まっている（超越関数を使わず、角は定数の表。どの OS でも同じバイト列。試験 `digests_are_fixed` が
//! BLAKE3 を照らす）ので、git には入れない。
//!
//! 文字の入力（`text-*`・`font-*`。M5）の作り手は [`sumie_testkit::text_bombs`]。書体の爆弾は、渡す書体を `fonts/<名前>/` に
//! 並べ、`index.jsonl` の `fonts` に書く（`bench-sumie --fonts` に渡す）。`--small` は文字の入力の小さい版だけを
//! `local/heavy-small` に作る（形を目で見るため）。
//!
//! Kura の遅い入力 S1〜S7 は、Kura の `docs/editing.md` §9.5・`svg_worker` の注釈と、Kura の試験の入力（`SLOW_SHAPE`・
//! `SLOW_DECODE`・pattern の入れ子）から作る。S1・S4 の 1 本・pattern の入れ子は Kura の試験の入力と同じ形。ほかは説明から
//! 作った同じ性質の入力（Kura の元の入力の写しではない）。地図風の線と S5 は Kura の元の引数が分からない（architecture.md §10）。

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use sumie_testkit::chacha::ChaCha;
use sumie_testkit::jsonl::Line;
use sumie_testkit::text_bombs::{Input, Size, benches, bombs};

use crate::corpus::{arg, workspace_root};

/// 図形の入力（名前・引数の説明・中身）。
fn shapes() -> Vec<(&'static str, &'static str, String)> {
    vec![
        (
            "map-lines",
            "4096×4096・折れ線 1,000 本 × 300 区間（30 万区間）・ランダムウォーク 1 歩 2〜12 画素・線の幅 1.5・継ぎ目と端 round・種 1",
            map_lines(),
        ),
        (
            "map-shapes",
            "4096×4096・閉じた path 45,000 本（1 本 20 頂点・半径 4〜20 画素を頂点ごとに 0.6〜1.0 倍に揺らす（2.4〜20 画素）・8 色の塗り）・種 2",
            map_shapes(),
        ),
        (
            "s1-rotated-thick-stroke",
            "100×100・translate(1e9) と rotate(-12.5) の下の、太さ 1e7 の線の 3 次曲線 2 区間（Kura の試験の SLOW_SHAPE と同じ形。Kura：release で 2.6 秒）",
            s1(),
        ),
        ("s2-many-stops", "1000×1000・stop 10 万のグラデーションで塗った全面の rect 10 枚（Kura：32 秒）", s2()),
        (
            "s3-same-offset-stops",
            "100×100・offset がすべて 0.5 の stop 40 万のグラデーション（Kura：40 万個で形 14 秒）",
            s3(),
        ),
        (
            "s4-fine-dashes-one",
            "1000×1000・3 次曲線 1 本・太さ 3・破線 0.0005 0.000501・丸い端（Kura の試験の SLOW_DECODE と同じ形。Kura：8.9 秒）",
            s4_one(),
        ),
        ("s4-fine-dashes-37", "1000×1000・SLOW_DECODE の曲線を縦にずらした 37 本（Kura：37 本で 310 秒）", s4_37()),
        (
            "s5-rotated-pattern",
            "4000×4000・patternTransform rotate(30) の 4×4 のタイルで塗った全面（Kura の元の引数は分からない。Kura：102 秒）",
            s5(),
        ),
        (
            "s6-textpath-unseparated-transform",
            "200×100・区切りのない数の transform（translate(10-5)）を持つ path へのふつうの textPath（かならず描く互換の例）",
            s6(),
        ),
        (
            "s7-turbulence-octaves",
            "1000×1000・numOctaves 1000 の feTurbulence（Kura の大きさは分からない。Kura：18 秒）",
            s7(),
        ),
        (
            "bomb-use-doubling-16",
            "200×200・use の倍々 16 段（2^16 個。usvg 0.48.1 の節の上限の内で受ける最大）",
            bomb_use(16),
        ),
        ("bomb-use-doubling-17", "200×200・use の倍々 17 段（2^17 個。usvg が節の上限で断る）", bomb_use(17)),
        (
            "bomb-pattern-nesting",
            "8×8・objectBoundingBox の pattern の入れ子 16 段・1 段に参照 2 つ（Kura の試験の形を 16 段に。2^16 の複製）",
            bomb_pattern(16),
        ),
        ("bomb-marker-dup", "1000×1000・頂点 10 万の path の marker-mid（marker の複製）", bomb_marker()),
        (
            "bomb-huge-tile-obb",
            "16×12（viewBox 8×6）・objectBoundingBox の 3×2 の pattern で塗った rx・ry 46666 の楕円（Kura の試験 huge_pattern_tiles_are_refused の形）",
            bomb_huge_tile(false),
        ),
        (
            "bomb-huge-tile-nested",
            "16×12（viewBox 8×6）・40000² の userSpaceOnUse のタイルを入れ子にした 2×2 の pattern（同じ試験の形）",
            bomb_huge_tile(true),
        ),
        (
            "bomb-pattern-nesting-23",
            "8×8・objectBoundingBox の pattern の入れ子 23 段・1 段に参照 2 つ（Kura の試験と同じ形。2^23 の複製）",
            bomb_pattern(23),
        ),
        (
            "bomb-layer-16384",
            "16384×16384・不透明度 .5 の群の中の 2e6×2e6 の rect（Kura の試験 render_budget_refuses_resource_bombs の layer）",
            bomb_layer(),
        ),
        ("bomb-far-ellipse", "16×16・rotate(11 4 3) の下の ry 1.3e37 の楕円の線（同じ試験の far）", bomb_far_ellipse()),
        (
            "bomb-fine-hatch",
            "256×256・太さ 0.01 の線 600 本の 8×8 の pattern を 2,000 の rect で使い、mask と不透明度 .8 を掛ける（同じ試験の fine からぼかしを除いたもの）",
            bomb_fine_hatch(),
        ),
        (
            "bomb-redraw-pattern-3000",
            "64×64・3 次曲線 4,000 本の path の 64×64 の pattern を 3,000 回参照（Kura の試験 redrawn_points_are_charged_per_reference の形）",
            bomb_redraw("pattern", 3000),
        ),
        (
            "bomb-redraw-clip-3000",
            "64×64・同じ曲線の clipPath を 3,000 回参照（同じ試験の文字の形を曲線に替えたもの）",
            bomb_redraw("clip", 3000),
        ),
        (
            "bomb-redraw-mask-3000",
            "64×64・同じ曲線の userSpaceOnUse の mask を 3,000 回参照（同じ試験の文字の形を曲線に替えたもの）",
            bomb_redraw("mask", 3000),
        ),
        ("bomb-dashes-1", "64×64・破線 0.0001 の対角線 1 本（同じ試験の破線）", bomb_dashes(1)),
        ("bomb-dashes-1000", "64×64・破線 0.0001 の対角線 1,000 本（同じ試験の破線）", bomb_dashes(1000)),
        (
            "hair-dash-1000",
            "1024×1024・太さ 0.5・破線 3 2 の斜めの線 1,000 本（見える部分 約 21 万。細い線の破線の見積もり。ADR-191）",
            hair_dashes(),
        ),
    ]
}

/// 文字の入力（爆弾と計測）。
fn texts(size: Size) -> Vec<Input> {
    let mut out = bombs(size);
    out.extend(benches(size));
    out
}

/// 入力の印：SVG の BLAKE3。渡す書体があれば、長さと中身を続けたもの。
fn digest(svg: &[u8], fonts: &[Vec<u8>]) -> String {
    let mut h = blake3::Hasher::new();
    h.update(svg);
    for f in fonts {
        h.update(&(f.len() as u64).to_le_bytes());
        h.update(f);
    }
    h.finalize().to_hex().to_string()
}

/// 小さい版の `params` の頭（作り手の引数の説明は、大きい版のもの）。
const SMALL: &str = "同じ形の小さい版。大きい版の引数：";

pub fn run(args: &[String]) -> Result<(), String> {
    crate::corpus::check_args(args, &["--out"], &["--small"], 0)?;
    let small = args.iter().any(|a| a == "--small");
    let folder = if small { "local/heavy-small" } else { "local/heavy" };
    let out = arg(args, "--out").map(PathBuf::from).unwrap_or_else(|| workspace_root().join(folder));
    // 大きい版と小さい版は名前が同じなので、片方の置き場をもう片方で上書きしない。途中で止まって一覧のない置き場でも分かるように、
    // 書き始める前に印を置く
    let (kind, other) = if small { ("小さい版", "大きい版") } else { ("大きい版", "小さい版") };
    let mark = out.join("size.txt");
    let old = std::fs::read_to_string(out.join("index.jsonl")).unwrap_or_default();
    let marked = std::fs::read_to_string(&mark).unwrap_or_default();
    if marked == other || (!old.is_empty() && old.contains(SMALL) != small) {
        return Err(format!("{} には{other}がある。{kind}は別のフォルダに出す（--out）", out.display()));
    }
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    std::fs::write(&mark, kind).map_err(|e| e.to_string())?;
    let mut index = String::new();
    let mut changed = Vec::new();
    let mut add = |name: &'static str, svg: &str, fonts: &[Vec<u8>], params: &str, notes: Option<(&str, &str)>| {
        let now = digest(svg.as_bytes(), fonts);
        if !small && recorded(name) != Some(now.as_str()) {
            changed.push(format!("    (\"{name}\", \"{now}\"),\n"));
        }
        let file = format!("{name}.svg");
        std::fs::write(out.join(&file), svg).map_err(|e| e.to_string())?;
        let mut l = Line::new()
            .str("path", file.as_str())
            .str("source", "gen-heavy")
            .str("category", name)
            .str("scope", "in")
            .int("bytes", svg.len() as u64)
            .str("blake3", blake3::hash(svg.as_bytes()).to_hex().to_string())
            .str("made", now.as_str())
            .str("features", crate::corpus::features(svg.as_bytes()).join(","))
            .str("params", if small { format!("{SMALL}{params}") } else { params.to_string() });
        if let Some((expect, look)) = notes {
            l = l.str("expect", expect).str("look", look);
        }
        if !fonts.is_empty() {
            l = l.str("fonts", write_fonts(&out, name, fonts)?);
        }
        index.push_str(&l.to_json());
        index.push('\n');
        println!("{name}：{} バイト・書体 {} バイト", svg.len(), fonts.iter().map(Vec::len).sum::<usize>());
        Ok::<(), String>(())
    };
    if !small {
        for (name, params, svg) in shapes() {
            add(name, &svg, &[], params, None)?;
        }
    }
    for i in texts(if small { Size::Small } else { Size::Full }) {
        add(i.name, &i.svg, &i.fonts, &i.params, Some((i.expect.text(), i.look)))?;
    }
    std::fs::write(out.join("index.jsonl"), index).map_err(|e| e.to_string())?;
    if !changed.is_empty() {
        return Err(format!(
            "記録した BLAKE3（DIGESTS）と違う入力（作り方を変えたなら DIGESTS と architecture.md §10 を直す）：\n{}",
            changed.concat()
        ));
    }
    Ok(())
}

/// 書体の爆弾の書体を `fonts/<名前>/` に、渡す順の名前で書く。書いたフォルダ（`out` から）を返す。
fn write_fonts(out: &Path, name: &str, fonts: &[Vec<u8>]) -> Result<String, String> {
    let folder = format!("fonts/{name}");
    let dir = out.join(&folder);
    // 前の回の書体を残さない
    if dir.exists() {
        std::fs::remove_dir_all(&dir).map_err(|e| format!("{}：{e}", dir.display()))?;
    }
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    for (k, f) in fonts.iter().enumerate() {
        let kind = match f.first_chunk::<4>() {
            Some(b"ttcf") => "ttc",
            Some(b"OTTO") => "otf",
            _ => "ttf",
        };
        std::fs::write(dir.join(format!("{k:03}.{kind}")), f).map_err(|e| e.to_string())?;
    }
    Ok(folder)
}

/// SVG（`svg` は `file` の中身）と渡す書体のフォルダが、一覧の行の印 `made` のままで、今の作り手の作るものか（後ろは記録と照らす。
/// 小さい版は記録がないので、一覧とだけ照らす）。
pub fn is_current(line: &Line, svg: &[u8], file: &Path) -> Result<bool, String> {
    // 渡すときと同じ読み方（書体の拡張子のファイルだけを、道の順に）
    let own = line.get_str("fonts").map(|f| file.with_file_name(f));
    let read = |p: &PathBuf| std::fs::read(p).map_err(|e| format!("{}：{e}", p.display()));
    let fonts = crate::oracle::font_files(own.as_slice()).iter().map(read).collect::<Result<Vec<_>, _>>()?;
    let made = line.get_str("made");
    let small = line.get_str("params").is_some_and(|p| p.starts_with(SMALL));
    let known = small || made == line.get_str("category").and_then(recorded);
    Ok(known && made == Some(digest(svg, &fonts).as_str()))
}

/// `gen-heavy` の入力が一覧と違えば、その説明（[`crate::bench_sumie`] が知らせる）：SVG か書体が今の作り手の作るものと違う・書体の爆弾に
/// 別のフォルダの書体を渡している・文字の入力の名前なのに一覧から引けない。
pub fn differs(file: &Path, svg: &[u8], from: &str) -> Option<String> {
    let index = std::fs::read_to_string(file.with_file_name("index.jsonl")).unwrap_or_default();
    let name = file.file_name()?.to_str()?;
    let line = index.lines().filter_map(|l| Line::parse(l).ok()).find(|l| l.get_str("path") == Some(name));
    let Some(line) = line else {
        let ours = texts(Size::Small).iter().any(|i| name.strip_suffix(".svg") == Some(i.name));
        return ours.then(|| format!("{} が一覧（index.jsonl）にないので、渡す書体を確かめられない", file.display()));
    };
    if line.get_str("source") != Some("gen-heavy") {
        return None;
    }
    if !is_current(&line, svg, file).unwrap_or(false) {
        return Some(format!("{} か、その書体は、今の作り手の作るものと違う", file.display()));
    }
    let own = file.with_file_name(line.get_str("fonts")?);
    let same = std::fs::canonicalize(from).ok().is_some_and(|f| std::fs::canonicalize(&own).ok() == Some(f));
    (!same).then(|| format!("{} は {} の書体で測る入力（いまは --fonts {from}）", file.display(), own.display()))
}

/// 記録した BLAKE3。
fn recorded(name: &str) -> Option<&'static str> {
    DIGESTS.iter().find(|(n, _)| *n == name).map(|(_, d)| *d)
}

fn head(w: u32, h: u32) -> String {
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" width=\"{w}\" height=\"{h}\" viewBox=\"0 0 {w} {h}\">\n"
    )
}

fn map_lines() -> String {
    let mut r = ChaCha::from_u64(1);
    let mut s = head(4096, 4096);
    s.push_str(
        "<g fill=\"none\" stroke=\"#333\" stroke-width=\"1.5\" stroke-linejoin=\"round\" stroke-linecap=\"round\">\n",
    );
    for _ in 0..1000 {
        let (mut x, mut y) = (r.below(4096) as i64, r.below(4096) as i64);
        let _ = write!(s, "<path d=\"M{x} {y}");
        for _ in 0..300 {
            let step = r.range(2, 12) as i64;
            let dir = r.below(8);
            let (dx, dy) = [(1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1), (0, -1), (1, -1)][dir as usize];
            x = (x + dx * step).clamp(0, 4095);
            y = (y + dy * step).clamp(0, 4095);
            let _ = write!(s, "L{x} {y}");
        }
        s.push_str("\"/>\n");
    }
    s.push_str("</g>\n</svg>\n");
    s
}

/// 20 等分の角の cos・sin（定数。std の超越関数は OS の libm を呼ぶので、どの OS でも同じバイト列にするため表にする）。
const ANGLES_20: [(f64, f64); 20] = [
    (1.0, 0.0),
    (0.9510565162951535, 0.3090169943749474),
    (0.8090169943749475, 0.5877852522924731),
    (0.5877852522924731, 0.8090169943749475),
    (0.30901699437494745, 0.9510565162951535),
    (6.123233995736766e-17, 1.0),
    (-0.30901699437494734, 0.9510565162951536),
    (-0.587785252292473, 0.8090169943749475),
    (-0.8090169943749473, 0.5877852522924732),
    (-0.9510565162951535, 0.3090169943749475),
    (-1.0, 1.2246467991473532e-16),
    (-0.9510565162951538, -0.3090169943749469),
    (-0.8090169943749475, -0.587785252292473),
    (-0.5877852522924732, -0.8090169943749473),
    (-0.30901699437494756, -0.9510565162951535),
    (-1.8369701987210297e-16, -1.0),
    (0.30901699437494723, -0.9510565162951536),
    (0.5877852522924729, -0.8090169943749476),
    (0.8090169943749473, -0.5877852522924734),
    (0.9510565162951535, -0.3090169943749477),
];

fn map_shapes() -> String {
    let mut r = ChaCha::from_u64(2);
    let colors = ["#e6194b", "#3cb44b", "#ffe119", "#4363d8", "#f58231", "#911eb4", "#46f0f0", "#f032e6"];
    let mut s = head(4096, 4096);
    for _ in 0..45_000 {
        let (cx, cy) = (r.below(4096) as f64, r.below(4096) as f64);
        let rad = r.range(4, 20) as f64;
        let c = colors[r.below(8) as usize];
        let _ = write!(s, "<path fill=\"{c}\" d=\"M");
        for (k, (c, sn)) in ANGLES_20.iter().enumerate() {
            // 角は決まった 20 等分。半径だけを揺らす
            let rr = rad * (0.6 + 0.4 * r.unit_f64());
            let _ = write!(s, "{}{:.2} {:.2}", if k == 0 { "" } else { "L" }, cx + rr * c, cy + rr * sn);
        }
        s.push_str("Z\"/>\n");
    }
    s.push_str("</svg>\n");
    s
}

fn s1() -> String {
    let mut s = head(100, 100);
    s.push_str(
        "<g transform=\"translate(1e9)\"><path d=\"m 30.2,100.5 c 20.1,-30.4 60.2,-30.4 80.3,0 s 60.2,30.4 80.3,0\" \
         fill=\"none\" stroke=\"#000\" stroke-width=\"1e7\" transform=\"rotate(-12.5)\"/></g>\n</svg>\n",
    );
    s
}

fn gradient_rects(size: u32, stops: &str, n: u32) -> String {
    let mut s = head(size, size);
    let _ = writeln!(s, "<defs><linearGradient id=\"g\">{stops}</linearGradient></defs>");
    for _ in 0..n {
        let _ = writeln!(s, "<rect width=\"{size}\" height=\"{size}\" fill=\"url(#g)\"/>");
    }
    s.push_str("</svg>\n");
    s
}

fn s2() -> String {
    let mut stops = String::new();
    for k in 0..100_000u32 {
        let _ = write!(
            stops,
            "<stop offset=\"{:.5}\" stop-color=\"#{:06x}\"/>",
            f64::from(k) / 100_000.0,
            k.wrapping_mul(2_654_435_761) & 0xff_ffff
        );
    }
    gradient_rects(1000, &stops, 10)
}

fn s3() -> String {
    // stop を短く書いて 40 万個を 16 MiB（Kura の入力の上限）に収める
    let mut stops = String::new();
    for k in 0..400_000u32 {
        let _ = write!(stops, "<stop offset=\".5\" stop-color=\"#{:03x}\"/>", k.wrapping_mul(40503) & 0xfff);
    }
    gradient_rects(100, &stops, 1)
}

/// Kura の試験の SLOW_DECODE の曲線（`dy` だけ縦にずらす）。
fn slow_decode_path(dy: u32) -> String {
    format!(
        "<path d=\"M0 {0} C300 {1} 700 {2} 1000 {0}\" stroke=\"black\" stroke-width=\"3\" stroke-linecap=\"round\" \
         stroke-dasharray=\"0.0005 0.000501\" fill=\"none\"/>\n",
        5 + dy,
        dy,
        10 + dy
    )
}

fn s4_one() -> String {
    let mut s = head(1000, 1000);
    s.push_str(&slow_decode_path(0));
    s.push_str("</svg>\n");
    s
}

fn s4_37() -> String {
    let mut s = head(1000, 1000);
    for k in 0..37 {
        s.push_str(&slow_decode_path(k * 26));
    }
    s.push_str("</svg>\n");
    s
}

fn s5() -> String {
    let mut s = head(4000, 4000);
    s.push_str(
        "<defs><pattern id=\"p\" width=\"4\" height=\"4\" patternUnits=\"userSpaceOnUse\" patternTransform=\"rotate(30)\">\
         <rect width=\"2\" height=\"2\" fill=\"#c00\"/><circle cx=\"3\" cy=\"3\" r=\"1\" fill=\"#00c\"/></pattern></defs>\n\
         <rect width=\"4000\" height=\"4000\" fill=\"url(#p)\"/>\n</svg>\n",
    );
    s
}

fn s6() -> String {
    let mut s = head(200, 100);
    s.push_str(
        "<defs><path id=\"p\" transform=\"translate(10-5)\" d=\"M10 80 Q100 10 190 80\"/></defs>\n\
         <text font-family=\"sans-serif\" font-size=\"16\"><textPath xlink:href=\"#p\">sumie textPath</textPath></text>\n</svg>\n",
    );
    s
}

fn s7() -> String {
    let mut s = head(1000, 1000);
    s.push_str(
        "<filter id=\"t\" x=\"0\" y=\"0\" width=\"1\" height=\"1\"><feTurbulence baseFrequency=\"0.01\" numOctaves=\"1000\"/></filter>\n\
         <rect width=\"1000\" height=\"1000\" filter=\"url(#t)\"/>\n</svg>\n",
    );
    s
}

fn bomb_use(levels: u32) -> String {
    let mut s = head(200, 200);
    s.push_str("<defs><rect id=\"u0\" width=\"1\" height=\"1\" fill=\"#000\"/>\n");
    for k in 1..=levels {
        let _ =
            writeln!(s, "<g id=\"u{k}\"><use xlink:href=\"#u{0}\"/><use xlink:href=\"#u{0}\" x=\"0.001\"/></g>", k - 1);
    }
    let _ = writeln!(s, "</defs>\n<use xlink:href=\"#u{levels}\"/>\n</svg>");
    s
}

/// Kura の試験（`nested_pattern_clones_are_refused_before_usvg`）と同じ形の入れ子：1 段に 2 つの rect が下の段を塗る。
fn bomb_pattern(levels: u32) -> String {
    let mut s = head(8, 8);
    s.push_str("<defs>\n<pattern id=\"p0\" width=\".5\" height=\".5\"><rect width=\"1\" height=\"1\"/></pattern>\n");
    for k in 1..=levels {
        let _ = writeln!(
            s,
            "<pattern id=\"p{k}\" width=\".5\" height=\".5\"><rect width=\".5\" height=\".5\" fill=\"url(#p{0})\"/>\
             <rect x=\".5\" width=\".5\" height=\".5\" fill=\"url(#p{0})\"/></pattern>",
            k - 1
        );
    }
    let _ = writeln!(s, "</defs>\n<rect width=\"8\" height=\"8\" fill=\"url(#p{levels})\"/>\n</svg>");
    s
}

/// Kura の試験（`huge_pattern_tiles_are_refused`）の形：外接矩形の比の巨大なタイル（`nested` は入れ子の 40000² のタイル）。
fn bomb_huge_tile(nested: bool) -> String {
    let mut s = String::from(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"16\" height=\"12\" viewBox=\"0 0 8 6\">\n<defs>",
    );
    if nested {
        s.push_str(
            "<pattern id=\"q\" width=\"40000\" height=\"40000\" patternUnits=\"userSpaceOnUse\"><rect width=\"1\" height=\"1\"/></pattern>\
             <pattern id=\"p\" width=\"2\" height=\"2\" patternUnits=\"userSpaceOnUse\"><rect width=\"2\" height=\"2\" fill=\"url(#q)\"/></pattern>\
             </defs>\n<rect width=\"8\" height=\"6\" fill=\"url(#p)\"/>\n</svg>\n",
        );
    } else {
        s.push_str(
            "<pattern id=\"p\" width=\"3\" height=\"2\"><rect width=\"1\" height=\"1\"/></pattern></defs>\n\
             <ellipse cx=\"4\" cy=\"3\" rx=\"46666\" ry=\"46666\" fill=\"url(#p)\"/>\n</svg>\n",
        );
    }
    s
}

/// Kura の試験（`render_budget_refuses_resource_bombs`）の `layer`：キャンバスを覆う不透明度の群。
fn bomb_layer() -> String {
    let mut s = head(16384, 16384);
    s.push_str("<g opacity=\".5\"><rect x=\"-1e6\" y=\"-1e6\" width=\"2e6\" height=\"2e6\"/></g>\n</svg>\n");
    s
}

/// 同じ試験の `far`：変形のあとの座標が極端な楕円の線。
fn bomb_far_ellipse() -> String {
    let mut s = head(16, 16);
    s.push_str(
        "<g transform=\"rotate(11 4 3)\"><ellipse cx=\"4\" cy=\"3\" ry=\"1.3e37\" stroke=\"black\"/></g>\n</svg>\n",
    );
    s
}

/// 同じ試験の `fine`（ぼかしを除く）：細い線の hatch の pattern を 2,000 回使い、mask と不透明度を掛ける。
fn bomb_fine_hatch() -> String {
    let mut s = head(256, 256);
    s.push_str("<defs><pattern id=\"h\" width=\"8\" height=\"8\" patternUnits=\"userSpaceOnUse\">");
    for i in 0..600 {
        let _ = write!(s, "<line x1=\"{i}\" y1=\"0\" x2=\"{i}\" y2=\"8\" stroke=\"black\" stroke-width=\".01\"/>");
    }
    s.push_str("</pattern><mask id=\"m\"><rect width=\"256\" height=\"256\" fill=\"white\"/></mask></defs>\n");
    s.push_str("<g opacity=\".8\" mask=\"url(#m)\">\n");
    for i in 0..2000 {
        let _ =
            writeln!(s, "<rect x=\"{}\" y=\"{}\" width=\"5\" height=\"5\" fill=\"url(#h)\"/>", i % 40 * 6, i / 40 * 6);
    }
    s.push_str("</g>\n</svg>\n");
    s
}

/// Kura の試験（`redrawn_points_are_charged_per_reference`）の形：タイルいっぱいの曲線（3 次曲線 4,000 本）を pattern・
/// clipPath・mask（userSpaceOnUse）に入れて `refs` 回参照する（Kura の文字の形は曲線に替える）。
fn bomb_redraw(kind: &str, refs: u32) -> String {
    let mut s = head(64, 64);
    let curves = " C64 0 0 64 64 64 C0 64 64 0 0 0".repeat(2000);
    let attr = match kind {
        "pattern" => {
            let _ = writeln!(
                s,
                "<defs><pattern id=\"p\" patternUnits=\"userSpaceOnUse\" width=\"64\" height=\"64\"><path d=\"M0 0{curves}\"/></pattern></defs>"
            );
            "fill=\"url(#p)\""
        }
        "clip" => {
            let _ = writeln!(s, "<defs><clipPath id=\"c\"><path d=\"M0 0{curves}\"/></clipPath></defs>");
            "clip-path=\"url(#c)\""
        }
        _ => {
            let _ = writeln!(
                s,
                "<defs><mask id=\"m\" maskUnits=\"userSpaceOnUse\"><path d=\"M0 0{curves}\" fill=\"#fff\"/></mask></defs>"
            );
            "mask=\"url(#m)\""
        }
    };
    for _ in 0..refs {
        let _ = writeln!(s, "<rect width=\"10\" height=\"10\" {attr}/>");
    }
    s.push_str("</svg>\n");
    s
}

/// 同じ試験の細かい破線（1 本の path が見える部分 約 45 万本の破線になる。区切りは約 90 万）を `n` 本。
fn bomb_dashes(n: u32) -> String {
    let mut s = head(64, 64);
    for _ in 0..n {
        s.push_str("<path d=\"M0 0 L64 64\" fill=\"none\" stroke=\"#000\" stroke-dasharray=\"0.0001\"/>\n");
    }
    s.push_str("</svg>\n");
    s
}

/// 細い線の破線の見積もり（ADR-191）：1024×1024 に、太さ 0.5・破線 3 2 の斜めの線 1,000 本（区切りの多い細い線の破線）。
fn hair_dashes() -> String {
    let mut s = head(1024, 1024);
    for i in 0..1000u32 {
        let _ = writeln!(
            s,
            "<line x1=\"0\" y1=\"{i}\" x2=\"1024\" y2=\"{}\" stroke=\"#000\" stroke-width=\".5\" stroke-dasharray=\"3 2\"/>",
            (i + 200) % 1024
        );
    }
    s.push_str("</svg>\n");
    s
}

fn bomb_marker() -> String {
    let mut s = head(1000, 1000);
    s.push_str("<defs><marker id=\"m\" markerWidth=\"4\" markerHeight=\"4\" refX=\"2\" refY=\"2\"><circle cx=\"2\" cy=\"2\" r=\"2\"/></marker></defs>\n");
    s.push_str("<path fill=\"none\" stroke=\"#000\" marker-mid=\"url(#m)\" d=\"M0 0");
    let mut r = ChaCha::from_u64(3);
    for _ in 0..100_000 {
        let _ = write!(s, "L{} {}", r.below(1000), r.below(1000));
    }
    s.push_str("\"/>\n</svg>\n");
    s
}

/// 作る入力の BLAKE3（作り方を変えたら、architecture.md §10 の表と一緒に直す）。
const DIGESTS: &[(&str, &str)] = &[
    ("map-lines", "cca37a98e0e289bb524c31aa72435c9122526b62e9ed1f2aeee1841b76244fc4"),
    ("map-shapes", "99abf148456a3872d08be745c65d3ad23f089e945acd67c624ebf9d3d39e4b38"),
    ("s1-rotated-thick-stroke", "e12cbb6d9c4ee95a7279be38555520fe7ea01f7a4bfc66ac92ce5e8bf6f9d748"),
    ("s2-many-stops", "d8b1e62227d7b512d2905863edc4e1aaf9442236d5ce879043078ff4e3d9590f"),
    ("s3-same-offset-stops", "3f2c0950c0bfb58fb5b1c43c6c8ef86e7dc5dbb9ba73e14b76e275c0e0dbfabe"),
    ("s4-fine-dashes-one", "772e750d536f64b5326dbf308b3e46ab2495fd7b97fa758a9b9168513df4471f"),
    ("s4-fine-dashes-37", "c1fd8fa8b3cf0d7da4de4554404f0dd6186a3de4b1145b2dbc72a0d79f5815cb"),
    ("s5-rotated-pattern", "b6ac7e20be8be602a98141b11094942b2d4f6d92bdfa23b52884d1bebec8ef00"),
    ("s6-textpath-unseparated-transform", "2abda8d64c2b0ad7b3cdc82df8b3891e4852408ebcdb28a3904a2bd5a37847b7"),
    ("s7-turbulence-octaves", "cd2c2b47e3dd31d659874df464c684278089bb84cdb9e61adee2e06c4fcb6ec7"),
    ("bomb-use-doubling-16", "3233f0ca197d41d7ab6624966529a74b7ac992936e6183eae7abe52d9018ce1d"),
    ("bomb-use-doubling-17", "2abd61f9d7157222e552f0bd2aaf8919ef90f2693fe595c453437bc6acd89228"),
    ("bomb-pattern-nesting", "2a89dc3a517be9d62bba45239b80e0dbaae2318bebf32a74f813cfca953e9017"),
    ("bomb-marker-dup", "ad5ab0a3fcb6033f71926fc4591371efe13ebf69a2e17fe1215e04f29cac960f"),
    ("bomb-huge-tile-obb", "c63479fe608f52aa4e63c27fad38557936ccb5fc188f6dcddaa17225631c9175"),
    ("bomb-huge-tile-nested", "646e27b9c8abab8f9d7babae0dc43939e0f12a50505bcd757360ebf2490730df"),
    ("bomb-pattern-nesting-23", "d119682de8217c22e2dce695544f1a69d916184b99112b36f38deb8da486b75d"),
    ("bomb-layer-16384", "6196296484d1f4460387ebd1a969aab9704c5f59386210dbc507c72a3c2f693d"),
    ("bomb-far-ellipse", "57cd33d74a07e9e3d7c62be46be48f7d6aacf41b76aee6c9662af17e1a794d9c"),
    ("bomb-fine-hatch", "fe8e90c2d32c8d8df0614d180d0de7a29e25f80821a7e53f7aa76dd910d3fd6f"),
    ("bomb-redraw-pattern-3000", "4cafdc13c11488cffbaf77c9450b7cd87c45da721c25487f99e7d836f9c7932c"),
    ("bomb-redraw-clip-3000", "3103cf54129228d2560e4a3a190dd637901ccb0f392616a9481e9ed995d80645"),
    ("bomb-redraw-mask-3000", "05901c737254bbe225c20028ff943c1dc4d4b6cb918a0f47022ef11bca5a01d3"),
    ("bomb-dashes-1", "e1306a3fe7d5d1d75f4bfab4b40a3e062b8e71fc038ce09890ffb0598a16245a"),
    ("bomb-dashes-1000", "add7485bb15e03197780d4b85675f0db8d31b146d1f20e8332c29f00aa137e16"),
    ("hair-dash-1000", "15e911e3bd4794f2a4ae8135a36a23e59a4bed4bde526b5a801207a8f245b1c6"),
    ("text-chunk-6000", "f54f0c35226e25466519ec3cba772986d3f52144cec5ac13524a43e16c5ec2df"),
    ("text-labels-400", "df3dd470ac69e8a65b4af476d540d3e225ad86bfd8ea1e6b9385e5ea8a4800aa"),
    ("text-use-400", "55e58fbebc0493acc93ffaecc5e980d62b67fafc8dcec870228085ce5e85c11f"),
    ("text-use-wide-400", "19cca7a3b184005c612f5eb1064e4d65eb75bed7ee431bc93136d14d66c67b60"),
    ("text-tspans-1000", "c46d14e7907115f261ff8739dfdca6fbeee6fd9ec24c4f8b952b7ce0bebe6135"),
    ("text-redraw-pattern-3000", "ebaf9b97ebcd36e0d24f9ff8d1821adc0dbfe308a92998f08e4178b2f706b58d"),
    ("text-redraw-clip-3000", "f8532164a23ab21a2c672c7aea398c92c07f58570794088de4873f58f6c32ca7"),
    ("text-redraw-mask-3000", "c9a5013cf088e50a3c9e58eabd69d84aa2da79416d499a32bc19240614450545"),
    ("text-usual-labels-200", "010805dde8b550075b09976ff5162bdf2367d9bbf0246a5b429c8445fb02e667"),
    ("text-usual-rows-300", "64364bcdd26bf2fc23b239c9428a33ac8d77dca61dc17a51185b60e5d017c50d"),
    ("text-usual-english", "6d00433924a0430925f6978ea60dfaac199b3502e48c36037d1dfd71eb7b1867"),
    ("text-usual-japanese", "ccf496011e6e47decc64a6238c7fcbd6b8c95be42ce8119d47599537befa9c77"),
    ("text-usual-looks", "72333aff8c7edbd876e5c4506553507999e02d3e877877e4501229f14c10de82"),
    ("text-usual-map", "86a73051c756bb418f82f76583ad78fb430791627e1b8265ae5f3da0ff2a6ec9"),
    ("text-usual-map-japanese", "4ab8e41e81cd8f4391fd052d13fbdafe843186a31edcbb43a1e39ba02aeb2b32"),
    ("text-title-on-a-figure", "067c97c0b75ce7d4d96936b6316f6b33d6829102028fd4628dbc31a571b058e0"),
    ("text-use-doubling-size", "3ca1c5c868a9fb8e3de2a5e195dd196979e5e29e654ae1a08b04f4dcb9e9e23f"),
    ("text-use-doubling-style", "c83d7f0bcf33595bc51efb93c3013dca3de42ecc81ff918b9c516ac392d4502c"),
    ("text-optical-sizes-10000", "53288a7f3160bfdb306168ccd492ac8bc1364c2530f40a48dfd419209c092416"),
    ("text-marks-100000", "6b252845f45b4dcb020318e12caacd0406f2191e3ee574f12767e474874b1d84"),
    ("text-marks-sorted-100000", "1bdd9b4bc436fb55f41b30447677aebcb1be4b547029dcc8fc3b314abaf30f29"),
    ("text-marks-missing-100000", "a7425632a67d11aff51d5ac5fe52c24fcaf8d7553db75d0d26b5835f5d466213"),
    ("text-families-100000", "7f5aee503b5d862dbfc9aa1cdda14431c81da45430ee7e201df46f07fcc30030"),
    ("text-families-inherited", "f0362be16c4e4b2dda55f04a177e342781f0d83b7fee6d02ca4da25f4f5f08be"),
    ("text-families-texts-300", "b22f5e368146ac1b145399a96687797773036d84383ef36da1d373939b5c8af6"),
    ("text-settings-inherited", "b854d5f992a62572a85b35c4e523e600abf4692372bc228f845655bb030bd056"),
    ("text-axes-inherited", "de14b7f259eaa4cf093c06021c7eb3a671088c3775442df2deb1480c84f21dc2"),
    ("text-settings-texts-1000", "b89a9537d557dd72f3a56a56830a97133beb01e1782e517f0d3338674260d742"),
    ("text-axes-texts-2000", "42ee2765148e71e493183dd27d47cbf3e1cd2f3db330854598f7d8b92551f168"),
    ("text-missing-100000", "8da61dbecaf2b37c8929e9f4b2b3fa00b95253a9fba965235a3e6c9a0730f94f"),
    ("text-missing-45000", "e855886f7449518c32ac17a1f30bb9a75cbe7abd8bc07c78c79f4fa81fe21308"),
    ("text-missing-3000", "162e9ca2ffb70082c7a6ad932635399e19d15faac27d81c409006d698c1a5f0a"),
    ("text-repeated-missing-10000", "fc93546fe7a3c2b4c423ec18f2d97defa9bf5ca018fd8acbf4ade438f94bbf11"),
    ("text-nested-rotate-1000", "2ebe8c6dce7a8cf158eacc74569312918ebc39832cb5f8257de0d7a8e70c6475"),
    ("text-nested-rotate-outer-1000", "8c5a5606cc80a5490922da74ca11f52f91aad4441eda0190e332b35225663977"),
    ("text-nested-length-1000", "47d759316f431900c818ac039434f69157e4ef36ac4bf786c306c2624a6ba52f"),
    ("text-nested-shift-1000", "3726056e09686e57b42c8844993100e9a8346302664b63f453d1a7107848eaef"),
    ("text-length-glyphs-10000", "44de5f8f3083ec6a508d1eba228f626118c40436546d3529111c99b032634216"),
    ("text-spaces-1000000", "8fbdce4c5c9f1b19deddbc50d72b9e51c38df2853d77698d0a24ed1dced43a2a"),
    ("text-spaces-100000", "11ef55b6465032f8c733bc11e77417f070461beb9879e7eca3e336eeb3de5ae9"),
    ("text-empty-tspans-100000", "1914360fa5d2eb3905bdfc6c25af8b3f7384362e3da9f73f5d0d601efe1a878d"),
    ("text-extreme-numbers", "db54a8f9ddab72038ed8a7d6785aa5bfa25df059842a2e6ae5f9c9fc14919b7a"),
    ("text-extreme-strokes", "637bcddc5544a85af431065e94a791bc4d580f99c2388fcb3bedb5a220a851ae"),
    ("text-extreme-doubles", "0acca3d44b3c0d374df2ced5007069e1753c0be8e7b7c799f11f3132b92304e9"),
    ("text-x-list-1000000", "58111bd2e65e5e9fc4ee62c0ed9732ff7bf93bf590427fe61bebcd4f5ed68ee0"),
    ("text-rotate-list-100000", "1b89fc3350447983e1af004060d825f1cc49cdafaa04cd9c4ec031e419e23f67"),
    ("text-marker-10000", "7942ae8c96b0ba87cc338eb4aab36de7c1f043acc488cafdcbbde6a4233c02df"),
    ("text-use-contexts-10000", "e86e1b4576eb22d538655d2360f9d424464e93f3d33a1fb17a009f9d5e5f3a4f"),
    ("text-use-scales-10000", "bc0170d961e21ccc0ec15cdf9ce0fcfa8463e8efbc988c59f42bf42121ea552c"),
    ("text-tref-10000", "9b890eee3857d28ad8197efa1d4b85c659fec734832c568df4ac1a8cee1cd32f"),
    ("text-fe-image", "5e0dbdaab9fb540973610c939c6b8e9ca1c2157c16453dc1f2f421eb185ba27a"),
    ("text-filtered-tile", "540745126943298cc2c0678d0a6de4890367a813f18e37a5998d3baf6780d298"),
    ("text-hair-strokes", "b06a1e852e20d5bcb24f2239db016db287657b7cfe6f7d5a7ab0a27b342c6555"),
    ("text-fine-dashes", "884e10111b7804f1e2ceca8e99edc96939138c38b39e4730c44d02982b20d437"),
    ("font-gsub-doubling", "d88f7fd40b6d1185eca805578fdb6fd0b1adb8cb4de3ea3001b406d242af2bb0"),
    ("font-gsub-nested-doubling", "696272a887549e0bfb5e09fb8889c5ab0fc5dfd7040ee805804eed2ccc8fbdc5"),
    ("font-gsub-nested-growth", "8ea61d8b706a87ef4a6d1e7d7d0ae473e47348e0a4545916192dd3a719b52852"),
    ("font-gsub-mutual", "cfb4db0c226d2fbcd98a1442340c19758862ef4af2e72f7f8e771fae367c0966"),
    ("font-gsub-shared-features", "265ecc5eaf9df2f3258aba8685a87305c57afa591e018d27afe19ccce6a4b39c"),
    ("font-gsub-repeated-feature", "aee18af70dede2b97c94cc3480a3faba2ce80cc009c6d7dabdde755ab7e0b7fc"),
    ("font-gpos-cursive-swing", "fe91d44708c46c854d0d79a6d011ea088132e754e780d00d31ad0df78075084b"),
    ("font-gpos-mark-chain", "22197f115472b4284f7b21cba977c55cce655f711874edcd24a8131b87826e6b"),
    ("font-gsub-long-rules", "75f8198e88a07a05ba1a614fb58889dd287085b1aff10bd1fc4ed0d210eb2a73"),
    ("font-gsub-many-subtables", "afad7393e799d922a2d883a7ae6f275f158a024cffa99ef51b9c8f30466c2c58"),
    ("font-gpos-far-pairs", "ae9d3a50bf819f129ef56eb7c2cf512f998c8fc0d27b98dfe273be5931469df7"),
    ("font-gsub-one-cluster", "f9ca603e90be0b7d29cc9d9199ae80aaa7c16c313c9a6072952c92663d7d4f87"),
    ("font-kern-wide", "2e54fa062565670ee5f6a54fd28b1c6e7f1ec806a198326a8f5bc94476a61faf"),
    ("font-gsub-long-joins", "7bae7ae2561c2b086ae8df8d4e2bce4a575ff0362503153339fa8d8259ffb8c9"),
    ("font-gpos-ring", "854887c3badb2c18b815c7415190a4368919c955416ee48af3faec01c738a676"),
    ("font-gpos-cursive-chain", "2198ae598cd1ec73e85d948cdfc7385f1b89662c3cf5061f2c9b8536dd5c2793"),
    ("font-gpos-cursive-few", "50384351924353cbfb798a757a30913ff9450b6b1f02559e0d74691bf5aab9a4"),
    ("font-gpos-mark-chain-once", "41380ff20a4c2d94d4d6309e91ea708621e48277b8c1046997d9caa0c96d8349"),
    ("font-gsub-variations", "7842a65a1d5a5ad21b5ca6dda1c98078b6a5dbfb6d04f468ece77e11d5b766bb"),
    ("font-gsub-doubling-short", "7b6846fdb3e90996d70fcf515e5b884188dd3aa365e4074f5d791b5735f55e4a"),
    ("font-gsub-plans-10000", "a71374cfc61b2b30ead5425bdf21ff6c1300a229b0a9a04f1442c0af20856a05"),
    ("font-gsub-cluster-positions", "35beb888bd6ebd6d132a99980f2d27f97b5486e1f5b7605b6b588003eeb0bf58"),
    ("font-morx-stuck-quiet", "142dfd6e563a59f2efc74b2ccb2e2e0d251bd6afac528ff09dec00a5a6028727"),
    ("font-morx-stuck", "e5798b1a4813b5b696569658387c67d160a53e9df6453718530091e2d867fab6"),
    ("font-morx-stuck-replacing", "e2ed2276d2ee164153056ae36379eb04ab83d1be39a96b4d471e2272a878848b"),
    ("font-morx-stuck-ligature", "659d883f2ae0917e7768507de0cd6d9056a48e11677f41590af50a4c8cc56373"),
    ("font-morx-chains", "f20f45fd169b77dfdf1d3cb9d6b2451317a17d607ad4771a7ea0a7af1a28babc"),
    ("font-kerx-stuck", "78387433d56383d95b3417c197d3aafe166377b8d23d9eafb0459521b8344fdd"),
    ("font-kern-stuck", "b0c236bfac52832d0459a14763e5a1b8bb63b4d7ce22ec2d4a6d28c8c20c8c02"),
    ("font-huge-glyphs", "be54a40452be4601dfba2d77aa4b8789f7fd693d125b5714e3680840b1b9fb89"),
    ("font-huge-glyphs-256", "c562b30535819e6b98ee68ee96c24f09cde68b1d457f308e3fd867a218c3cb33"),
    ("font-huge-glyphs-20", "7e0d1a076c5b78620454f3ff0ac246c8270830f821be233a17148eb68e736a8d"),
    ("font-far-positions", "e505e194a5b83e62f42691f3adb2c020001f3d7ed352c42b36337e214b7a321c"),
    ("font-glyf-self", "ee3c44b43814858348d07e38d27793f22f0ffee67f7f02656b1b4cc8e2ced684"),
    ("font-glyf-doubling", "b3ef967a5290d8d79a62fceae007f2d4ae0072cb325edb237a526af1a8f93430"),
    ("font-cff-calls", "6876886c99191519afd1006e7af763a9912c60f52dca0823b23b8a418e7c8496"),
    ("font-glyf-flags", "214641b1c40a95bae7c0fd6b880e74e469f470537465d7a071fbe724b9dbb649"),
    ("font-glyf-points", "9299ae9bfefcb0a23f8485ac295979fa77837d5e0f12fef3fdf04f21579b9b13"),
    ("font-gvar-tuples", "df04bd9f3be01143895970da9ea8191a0207aca2130d276d68753e7922af6558"),
    ("font-gvar-heavy", "ab087c71e897a380f70bcd723df3be9d73bea45291b4fcde1b4d516d93073b0e"),
    ("font-cff-curves", "b7d4a42ac2e959a30fdda86210a0f91b2f993af3f41d4e6f6afcb74cbada82a8"),
    ("font-cff-rolls", "7d04cc7fd9e69fe6230d9fd583ea2e7f983ef39b19fb7319be2c8b45a1ec16ae"),
    ("font-cff-curves-bold", "2d25fda5eeaf8e4d2c60e4f211d749d384a155d0dddbb89f70daf0ef4527fe72"),
    ("font-var-regions", "3704eea919cdc8a98530e63c99070256d4dbe80e8747349a8661a36023a94bf1"),
    ("font-glyf-turned-each", "5bae6fcc9cb9a08371c5fc95360168e3826855067f1151255185e31f84f07e7f"),
    ("font-cmap12-count", "3122afe5cbb34119c462edc4d31c6a67c83d01c4752b2688acc836b904c88cf0"),
    ("font-cmap13-all", "bf6c9e4e9d92cad992e8853f249dc3850e42c34b095f7069775feebd4eb971e2"),
    ("font-loca-reversed", "52c92e54ddedd9adbcd66d0a77c68409f3af7de479c6c4036bf58d630cc67c53"),
    ("font-cff-fdselect", "581b2de358d77b636cd5b4586cfe1a212021bc4774b05383fc3bf0c282af4930"),
    ("font-cmap14-count", "4033dd70dc298f079b969b97785b773c36941dcdeb1fdc84e2a8f0fce4e03274"),
    ("font-sbix-strikes", "552a0435c56e812ef8820d2ff079f42eac63fb6832266f10721192e0db901ac7"),
    ("font-cmap4-overlap", "c773c360d194906bb1e15994c0f2e828dd447f2f84dacf835f65d5ed8585c334"),
    ("font-cmap12-ranges", "f8b1b7c00eae056446930ad1da6f77c48bfcf5dfa2dfd81f75a32d7d9a3b6e18"),
    ("font-name-records", "8667b3f168b1268b645dd862873a519e82875ac94d28a5cc33767c4d0d0cd20b"),
    ("font-name-long", "6e30c0b4f0b2c0fe811c28da7984f6a54a0592a0e26462d95342a6e2ea43efa5"),
    ("font-name-same", "e107a82e937ddb618a4108349b76d87d91da9a5f8215efee812f578132e407a4"),
    ("font-name-many", "0c545f41195224b00f9afa6f4281b0a82b0855006d1a59cea26c01ced29ea16a"),
    ("font-ttc-count", "3f47839210c517c657321429264f92d67f54ac810fca6c711012124272233e2b"),
    ("font-ttc-truncated", "3f5acdf91b70e6b83545fef0d3f1026656e4b24bd909a2bef338a7ba88e3bb6c"),
    ("font-same-family-4096", "e11ff1a588c714b1b88db12f15d957eab26a1448ece32d75ff03165868a6768b"),
    ("font-same-family-repeated", "1765530426884735b36e7201526b9a8ac00da49bde1f4cbe4d07388156ee0c19"),
    ("font-faces-4097", "ed4d0c134ccf2918596d22f4167de76557ab5aa34d05d659b44fb84021bd126b"),
    ("text-bench-english", "cb2da3982577865c9da25be5c8c46f6377118f21b4dc328b4aae335785c1275b"),
    ("text-bench-japanese", "a2d2904133b72a16616ba1f9768feafec9d5adcbd833dd0c0cc7585841871164"),
    ("text-bench-mixed", "a726c588c4e19da4aa706801efd27dd73915bee193ff56af3fde05c4e89b2bbb"),
    ("text-bench-large", "7ae8c220ca9348ac7b56ecd520f9fbe0edb3a610002610c70f7ff932ddc2e209"),
    ("text-bench-small", "23f48868fa492b5430154ddfc3ba0e8200b63386b48406b4574c7bd840522163"),
    ("text-bench-variable", "a5f6f752c430a4c7a04d8db2f839a7747e27bd42d652cc257ccbf655f1c638d9"),
    ("text-bench-aat", "a26007c46da4838168ad5062dab58dbd0f97adf16668a278284d74f283803278"),
];

#[cfg(test)]
mod tests {
    use super::*;

    /// 書体を足す・変える・欠くと、一覧の印と違う。
    #[test]
    fn changed_fonts_are_not_current() {
        let dir = std::env::temp_dir().join(format!("sumie-heavy-{}", std::process::id()));
        let fonts = [b"one".to_vec(), b"OTTO two".to_vec()];
        let folder = write_fonts(&dir, "x", &fonts).unwrap();
        let line =
            Line::new().str("params", SMALL).str("made", digest(b"<svg/>", &fonts)).str("fonts", folder.as_str());
        let current = |svg: &[u8]| is_current(&line, svg, &dir.join("x.svg")).unwrap();
        assert!(current(b"<svg/>") && !current(b"<svg />"));
        for (name, bytes) in [("001.otf", &b"OTTO two!"[..]), ("002.ttf", b"three")] {
            write_fonts(&dir, "x", &fonts).unwrap();
            std::fs::write(dir.join(&folder).join(name), bytes).unwrap();
            assert!(!current(b"<svg/>"), "{name}");
        }
        write_fonts(&dir, "x", &fonts[..1]).unwrap();
        assert!(!current(b"<svg/>"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 一覧と違う SVG・書体と、別のフォルダの書体を知らせる。`gen-heavy` のものでない一覧は見ない。
    #[test]
    fn changed_inputs_are_told() {
        let dir = std::env::temp_dir().join(format!("sumie-heavy-differs-{}", std::process::id()));
        let fonts = [b"one".to_vec()];
        let folder = write_fonts(&dir, "x", &fonts).unwrap();
        let (file, own) = (dir.join("x.svg"), dir.join(&folder));
        let index = |source: &str| {
            let line = Line::new().str("path", "x.svg").str("source", source).str("params", SMALL);
            let line = line.str("made", digest(b"<svg/>", &fonts)).str("fonts", folder.as_str());
            std::fs::write(dir.join("index.jsonl"), line.to_json()).unwrap();
        };
        let told = |svg: &[u8], from: &Path| differs(&file, svg, from.to_str().unwrap());
        index("gen-heavy");
        assert_eq!(told(b"<svg/>", &own), None);
        assert!(told(b"<svg/>", &dir).unwrap().contains("--fonts"));
        assert!(told(b"<svg />", &own).unwrap().contains("作り手"));
        std::fs::write(own.join("000.ttf"), b"one!").unwrap();
        assert!(told(b"<svg/>", &own).unwrap().contains("作り手"));
        index("w3c");
        assert_eq!(told(b"<svg />", &dir), None);
        // 一覧がない・行が壊れている
        let bomb = dir.join("font-gsub-mutual.svg");
        for index in ["", "{\"path\":\"font-gsub-mutual.svg\""] {
            std::fs::write(dir.join("index.jsonl"), index).unwrap();
            assert!(differs(&bomb, b"<svg/>", "none").unwrap().contains("一覧"), "{index}");
            assert_eq!(told(b"<svg/>", &own), None);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 小さい版の全部をまとめた BLAKE3（`attacks_text.rs` が公開の口で通すもの。1 件ずつの形は testkit の `shapes.txt`）。
    const SMALL_DIGEST: &str = "a8fe9f1b32c7c4a0b3d013f4975dfab2adb1738192d613610e6fa385f7bce869";

    #[test]
    fn small_versions_are_fixed() {
        let line = |i: Input| format!("{} {}\n", i.name, digest(i.svg.as_bytes(), &i.fonts));
        let all = digest(texts(Size::Small).into_iter().map(line).collect::<String>().as_bytes(), &[]);
        assert_eq!(all, SMALL_DIGEST, "小さい版が変わった（作り方を変えたなら、弱くなっていないかを見て直す）");
    }

    #[test]
    fn digests_are_fixed() {
        let mut got: Vec<(&str, String)> =
            shapes().into_iter().map(|(n, _, svg)| (n, digest(svg.as_bytes(), &[]))).collect();
        got.extend(texts(Size::Full).into_iter().map(|i| (i.name, digest(i.svg.as_bytes(), &i.fonts))));
        assert_eq!(got.len(), DIGESTS.len());
        for ((n, d), (en, ed)) in got.iter().zip(DIGESTS) {
            assert_eq!(n, en);
            assert_eq!(d, ed, "{n} のバイト列が変わった（作り方を変えたなら DIGESTS と architecture.md §10 を直す）");
        }
    }
}
