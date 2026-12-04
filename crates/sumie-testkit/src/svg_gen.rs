//! 構造から SVG を組み立てる生成器（ファズの `render_gen` と、種を固定した試験。ADR-100 (3)）。
//!
//! バイト列を選択の並びに読み替え、必ず整った SVG を書き出す（XML として壊れない。値の字句は決まった断片の組み合わせ）。
//! バイト列が尽きたら 0 を読んだものとする（どんな長さでも文書になる）。同じバイト列からは同じ文書。
//!
//! 出すもの：根の svg（幅・高さ・viewBox・preserveAspectRatio・background-color）・`<style>`・rect・circle・ellipse・line・
//! polyline・polygon・path（全命令・弧・極端な数）・g・defs・use・symbol・入れ子の svg・switch。値は transform（極端な倍率・
//! 回転・skew）・塗り・線・不透明度・線の太さ・端・継ぎ目・miterlimit・破線・位相・pathLength・vector-effect・
//! shape-rendering・fill-rule・paint-order・style 属性・CSS の transform・transform-origin・transform-box・% の長さ・
//! 根の transform・長いパス・群（opacity・mix-blend-mode・isolation）・clipPath と mask の参照・グラデーション・pattern・marker。
//! 文書の終わりに、画像（ファズのデコーダの data: の URL。pattern の中も）・切り取る入れ子の svg と symbol・CSS の個別の
//! 変形と図形の transform-box・グラデーションの変わり種（stop の受け継ぎ・重なり・href の鎖）・大きなキャンバス（256 の
//! タイルをまたぐ細い線と層）を足す（M3 の単位 G）。まだ描かない機能はまれにしか
//! 出さない（描く段まで届く割合を保つ）。`chance` は上のバイトで真になるので、0 のバイト（libFuzzer がよく入れる）は普通の枝を選ぶ（ファズの作り直しの
//! 2 回目のレビュー）。

use std::fmt::Write as _;

/// 選択の源（バイト列。尽きたら 0）。
struct Src<'a> {
    d: &'a [u8],
    i: usize,
    /// 後から足した選択（群）を読む、列の末尾から逆向きのカーソル（前からの選び方をずらさない：決めてある種の文書が
    /// 変わらない。C1 のレビュー 1 回目の直し）
    j: usize,
    /// キャンバスの大きさ（座標と大きさをこれに合わせる。描く段まで届き、画素を描く文書の割合を保つ）
    span: f64,
}

impl Src<'_> {
    fn byte(&mut self) -> u8 {
        let b = self.d.get(self.i).copied().unwrap_or(0);
        self.i += 1;
        b
    }

    fn below(&mut self, n: usize) -> usize {
        if n == 0 { 0 } else { usize::from(self.byte()) % n }
    }

    /// 確率およそ k/256 で真（上の k 個のバイトで真。0 のバイトは偽）。
    fn chance(&mut self, k: u8) -> bool {
        u16::from(self.byte()) + u16::from(k) > 255
    }

    fn pick<'b>(&mut self, xs: &'b [&'b str]) -> &'b str {
        xs.get(self.below(xs.len())).copied().unwrap_or("")
    }

    /// 末尾から逆向きに 1 バイト（尽きたら 0）。
    fn tail(&mut self) -> u8 {
        let b = self.d.len().checked_sub(self.j + 1).and_then(|k| self.d.get(k)).copied().unwrap_or(0);
        self.j += 1;
        b
    }

    fn tail_chance(&mut self, k: u8) -> bool {
        u16::from(self.tail()) + u16::from(k) > 255
    }

    fn tail_pick<'b>(&mut self, xs: &'b [&'b str]) -> &'b str {
        let n = xs.len();
        if n == 0 { "" } else { xs.get(usize::from(self.tail()) % n).copied().unwrap_or("") }
    }

    /// 末尾から読む、0〜`max` の 4 分の 1 の格子の数（0 のバイトは 0）。
    fn tail_num(&mut self, max: f64) -> f64 {
        ((f64::from(self.tail()) / 255.0 * max) * 4.0).round() / 4.0
    }

    fn done(&self) -> bool {
        self.i >= self.d.len()
    }
}

/// 極端な数の断片。
const EXTREME: &[&str] = &[
    "0",
    "-0",
    "1e-7",
    "-1e-7",
    "1e7",
    "-1e7",
    "1e15",
    "-1e15",
    "3.4e38",
    "1e300",
    "-1e300",
    "0.0001",
    "99999.5",
    "4503599627370496",
    ".5",
    "-.5",
    "1e-300",
    "2147483647",
    // 決まった箱（±2²²）の近く
    "4194304",
    "-4194303.75",
    "4194305",
];

/// キャンバスの中の座標（キャンバスの −5%〜105%。たいていは 4 分の 1 の格子、ときどき細かい端数）か、まれに極端な数。
fn coord(s: &mut Src<'_>) -> String {
    if s.chance(4) {
        return s.pick(EXTREME).to_string();
    }
    // 0 のバイトがキャンバスの中に来るようにずらす
    let v = (f64::from(s.byte().wrapping_add(40)) / 255.0 * 1.1 - 0.05) * s.span;
    let v = (v * 4.0).round() / 4.0;
    if s.chance(48) { format!("{}", v + f64::from(s.byte()) / 1024.0) } else { format!("{v}") }
}

/// 曲線の制御点（極端な数をさらにまれに。キャンバスにまたがる巨大な曲線は見積もりを上限まで回して遅い）。
fn control(s: &mut Src<'_>) -> String {
    if s.chance(2) {
        return s.pick(EXTREME).to_string();
    }
    let v = (f64::from(s.byte()) / 255.0 * 1.4 - 0.2) * s.span;
    format!("{}", (v * 4.0).round() / 4.0)
}

/// 正の大きさ（線の太さ・半径など。キャンバスの 1/2 まで）。
fn size(s: &mut Src<'_>) -> String {
    match s.below(10) {
        9 => s.pick(&["0", "0.3", "0.5", "0.8", "1"]).to_string(),
        8 if s.chance(64) => s.pick(EXTREME).to_string(),
        _ => format!("{}", ((f64::from(s.byte().wrapping_add(40)) / 255.0 * 0.5 * s.span) * 4.0).round() / 4.0 + 0.25),
    }
}

/// 図形の大きさ（幅・高さ・半径）。まれに % を付ける。
fn size_len(s: &mut Src<'_>) -> String {
    let v = size(s);
    if s.chance(30) { format!("{}%", s.byte() % 120) } else { v }
}

/// 線の太さ（ごく細い線から、キャンバスの 1/5 まで。まれに %）。
fn stroke_width(s: &mut Src<'_>) -> String {
    match s.below(8) {
        7 => s.pick(&["0.3", "0.5", "0.8", "1"]).to_string(),
        6 => s.pick(&["0.05", "0.1", "0.2", "0.25"]).to_string(),
        5 if s.chance(80) => format!("{}%", 1 + s.byte() % 10),
        _ => format!("{}", ((f64::from(s.byte()) / 255.0 * 0.2 * s.span) * 4.0).round() / 4.0 + 0.5),
    }
}

/// 長さ（単位か % をまれに付ける）。
fn length(s: &mut Src<'_>) -> String {
    let n = coord(s);
    let unit = if s.chance(40) { s.pick(&["%", "px", "em", "mm", "pt", "in"]) } else { "" };
    format!("{n}{unit}")
}

fn color(s: &mut Src<'_>) -> String {
    match s.below(10) {
        0 => "none".to_string(),
        1 => "currentColor".to_string(),
        2 => format!("#{:02x}{:02x}{:02x}{:02x}", s.byte(), s.byte(), s.byte(), s.byte()),
        3 => format!("rgb({},{},{})", s.byte(), s.byte(), s.byte()),
        4 => "transparent".to_string(),
        // グラデーションの参照（M3 の C3 から描く）か、壊れた参照の代わりの色
        5 if s.chance(24) => s.pick(&["url(#grad)", "url(#i0) red", "url(#none) blue"]).to_string(),
        _ => s.pick(&["black", "red", "green", "blue", "lime", "navy", "purple", "orange", "#808080"]).to_string(),
    }
}

fn transform(s: &mut Src<'_>) -> String {
    let mut t = String::new();
    for _ in 0..1 + s.below(3) {
        let part = match s.below(8) {
            0 => format!("translate({} {})", coord(s), coord(s)),
            1 => format!("scale({})", s.pick(&["2", "0.5", "-1", "1e-6", "1e6", "3", "0.25", "1 -1"])),
            2 => format!("scale({} {})", s.pick(&["2", "0.01", "100", "-1"]), s.pick(&["1", "1e-6", "4", "-2"])),
            3 => format!("rotate({})", s.pick(&["30", "45", "90", "-12.5", "180", "1e-9", "359.99"])),
            4 => format!("rotate({} {} {})", s.pick(&["30", "90", "-45"]), coord(s), coord(s)),
            5 => format!("skewX({})", s.pick(&["30", "-45", "89.9", "10"])),
            6 => format!("skewY({})", s.pick(&["30", "-60", "1"])),
            _ => {
                let scale = ["1", "0.5", "2", "-1", "0.25", "4", "1e-6", "-0.5"];
                let shear = ["0", "0", "0.2", "-0.3", "1", "-1"];
                format!(
                    "matrix({} {} {} {} {} {})",
                    s.pick(&scale),
                    s.pick(&shear),
                    s.pick(&shear),
                    s.pick(&scale),
                    coord(s),
                    coord(s)
                )
            }
        };
        t.push_str(&part);
        t.push(' ');
    }
    t.trim_end().to_string()
}

fn dasharray(s: &mut Src<'_>) -> String {
    match s.below(6) {
        0 => "none".to_string(),
        1 => s.pick(&["0.0005 0.000501", "1e-6", "0 1", "1 0", "-1 2"]).to_string(),
        2 => format!("{}%", s.byte() % 50),
        _ => {
            let n = 1 + s.below(5);
            (0..n).map(|_| format!("{}", f64::from(s.byte() % 20) * 0.5)).collect::<Vec<_>>().join(" ")
        }
    }
}

/// 線と塗りなどの属性（プレゼンテーション属性か style 属性の宣言として）。
fn paint_props(s: &mut Src<'_>) -> Vec<(String, String)> {
    let mut v = Vec::new();
    let pool: &[&str] = &[
        "fill",
        "stroke",
        "stroke-width",
        "stroke-linecap",
        "stroke-linejoin",
        "stroke-miterlimit",
        "stroke-dasharray",
        "stroke-dashoffset",
        "vector-effect",
        "shape-rendering",
        "fill-rule",
        "fill-opacity",
        "stroke-opacity",
        "opacity",
        "color",
        "visibility",
        "display",
        "paint-order",
        "transform-origin",
    ];
    for _ in 0..s.below(6) {
        let name = s.pick(pool);
        let value = match name {
            "fill" | "stroke" => color(s),
            "color" => s.pick(&["red", "blue", "#0f0"]).to_string(),
            "stroke-width" => size(s),
            "stroke-linecap" => s.pick(&["butt", "round", "square"]).to_string(),
            "stroke-linejoin" => s.pick(&["miter", "round", "bevel", "miter-clip", "arcs"]).to_string(),
            "stroke-miterlimit" => s.pick(&["1", "4", "0.5", "10", "1e6"]).to_string(),
            "stroke-dasharray" => dasharray(s),
            "stroke-dashoffset" => coord(s),
            "vector-effect" => s.pick(&["non-scaling-stroke", "none"]).to_string(),
            "shape-rendering" => s.pick(&["crispEdges", "optimizeSpeed", "geometricPrecision", "auto"]).to_string(),
            "fill-rule" => s.pick(&["evenodd", "nonzero"]).to_string(),
            "fill-opacity" | "stroke-opacity" => s.pick(&["0.5", "1", "0", "0.25"]).to_string(),
            // 群の層（M3 の C1 から描く。ほかの値は末尾から読む）
            "opacity" => {
                if s.chance(4) {
                    "0.5".to_string()
                } else {
                    s.tail_pick(&["1", "1", "0.8", "0.5", "0.25", "0", "0.004", "0.998", "1", "0.7"]).to_string()
                }
            }
            "visibility" => s.pick(&["visible", "hidden", "visible"]).to_string(),
            "paint-order" => s.pick(&["stroke", "normal", "markers stroke", "fill stroke", "stroke fill"]).to_string(),
            "transform-origin" => s.pick(&["center", "50% 50%", "10px 20px", "left top", "0 0"]).to_string(),
            _ => s.pick(&["inline", "inline", "inline", "none"]).to_string(),
        };
        // 同じ属性を 2 度書くと XML として壊れるので、名前の重なりは捨てる
        if !v.iter().any(|(n, _)| n == name) {
            v.push((name.to_string(), value));
        }
    }
    v
}

fn path_data(s: &mut Src<'_>) -> String {
    let mut d = format!("M{} {}", coord(s), coord(s));
    // たいていは 12 区間まで、ときどき長いパス
    let n = if s.chance(20) { 40 + s.below(60) } else { s.below(12) };
    for _ in 0..n {
        let cmd = s.pick(&[
            "L", "l", "H", "h", "V", "v", "C", "c", "S", "s", "Q", "q", "T", "t", "A", "a", "Z", "z", "M", "m",
        ]);
        let args = match cmd {
            "H" | "h" | "V" | "v" => coord(s),
            "L" | "l" | "T" | "t" | "M" | "m" => format!("{} {}", coord(s), coord(s)),
            "C" | "c" => (0..6).map(|k| if k < 4 { control(s) } else { coord(s) }).collect::<Vec<_>>().join(" "),
            "S" | "s" | "Q" | "q" => {
                (0..4).map(|k| if k < 2 { control(s) } else { coord(s) }).collect::<Vec<_>>().join(" ")
            }
            "A" | "a" => format!(
                "{} {} {} {} {} {} {}",
                size(s),
                size(s),
                s.pick(&["0", "30", "45", "90", "-20"]),
                s.below(2),
                s.below(2),
                coord(s),
                coord(s)
            ),
            _ => String::new(),
        };
        d.push(' ');
        d.push_str(cmd);
        d.push_str(&args);
    }
    d
}

fn points(s: &mut Src<'_>) -> String {
    let n = if s.chance(20) { 20 + s.below(60) } else { 1 + s.below(8) };
    (0..n).map(|_| format!("{},{}", coord(s), coord(s))).collect::<Vec<_>>().join(" ")
}

/// 生成の状態（付けた id の数・深さ・要素の数）。
struct Gen<'a, 'b> {
    s: &'b mut Src<'a>,
    ids: usize,
    count: usize,
    out: String,
}

impl Gen<'_, '_> {
    fn attr(&mut self, name: &str, value: &str) {
        let _ = write!(self.out, " {name}=\"{value}\"");
    }

    fn common(&mut self, shape: bool) {
        if self.s.chance(80) {
            let id = self.ids;
            self.ids += 1;
            self.attr("id", &format!("i{id}"));
        }
        if self.s.chance(40) {
            let c = self.s.pick(&["a", "b"]).to_string();
            self.attr("class", &c);
        }
        // clip-path と mask（参照先がなければ参照がないのと同じ。末尾から読む）
        let mut clipped = false;
        if self.s.tail_chance(24) {
            // 引けない参照も（隔てる。ADR-125）
            let v = self.s.tail_pick(&["url(#gc)", "url(#gc)", "url(#gc)", "url(#nothere)"]).to_string();
            self.attr("clip-path", &v);
            clipped = true;
        }
        if self.s.tail_chance(16) {
            // まとめの文法の mode と、層 1 つなら効かない言葉も（ADR-136）
            let v = self
                .s
                .tail_pick(&[
                    "url(#gm)",
                    "url(#gm)",
                    "url(#gm) alpha",
                    "url(#gm) luminance 0 0 / 10px no-repeat fill-box",
                ])
                .to_string();
            self.attr("mask", &v);
        }
        // marker（M3 の C5 から描く。末尾から読む。参照先は文書の終わりの gk）
        if self.s.tail_chance(20) {
            let v = self.s.tail_pick(&["marker-start", "marker-mid", "marker-end", "marker"]).to_string();
            self.attr(&v, "url(#gk)");
        }
        // CSS の基本の形の clip-path（ADR-130。属性を 2 度書かない）
        if !clipped && self.s.tail_chance(32) {
            let v = self
                .s
                .tail_pick(&[
                    "circle(40%)",
                    "circle(closest-side at right 3px top 2px)",
                    "ellipse(30% 20% at 40% 60%) fill-box",
                    "inset(10% 5px round 4px 20% / 3px)",
                    "rect(auto 80% 90% 5px round 10%)",
                    "xywh(5% 10% 60% 50%) view-box",
                    "polygon(evenodd, 0 0, 100% 10%, 30% 100%, 80% 70%)",
                    "path(evenodd, 'M0 0H40V40ZM5 5H20V20Z')",
                    "stroke-box",
                    "margin-box circle()",
                ])
                .to_string();
            self.attr("clip-path", &v);
        }
        if self.s.chance(60) {
            let t = transform(self.s);
            self.attr("transform", &t);
        }
        let mut props = paint_props(self.s);
        // 図形のおよそ半分に線（色と太さ）を付け、線があれば破線を高い割合で（描く段の線と破線まで届かせる）
        if shape && self.s.chance(128) {
            let mut put = |n: &str, v: String| {
                props.retain(|(m, _)| m != n);
                props.push((n.to_string(), v));
            };
            let c = self.s.pick(&["black", "red", "navy", "#0a0", "rgb(200,100,0)"]).to_string();
            put("stroke", c);
            put("stroke-width", stroke_width(self.s));
            if self.s.chance(140) {
                let d = (0..1 + self.s.below(4))
                    .map(|_| format!("{}", f64::from(1 + self.s.byte() % 24) * 0.5))
                    .collect::<Vec<_>>()
                    .join(" ");
                put("stroke-dasharray", d);
                if self.s.chance(100) {
                    put("stroke-dashoffset", coord(self.s));
                }
            }
            if self.s.chance(100) {
                let j = self.s.pick(&["round", "bevel", "miter", "miter-clip"]).to_string();
                put("stroke-linejoin", j);
                let c = self.s.pick(&["round", "square", "butt"]).to_string();
                put("stroke-linecap", c);
                if self.s.chance(80) {
                    let m = self.s.pick(&["1", "1.5", "4", "10", "0.5"]).to_string();
                    put("stroke-miterlimit", m);
                }
            }
        }
        // CSS のプロパティとしてだけ書く宣言（変形と、その原点と箱）
        let mut css: Vec<(String, String)> = Vec::new();
        if self.s.chance(24) {
            let t = self.s.pick(&["rotate(30deg)", "translate(5px, 3px)", "scale(2)", "skewX(10deg)", "none"]);
            css.push(("transform".to_string(), t.to_string()));
        }
        // 群の混ぜ方と隔て（CSS のプロパティとしてだけ読む混ぜ方。M3 の C1 から描く）
        if self.s.tail_chance(32) {
            let m = self.s.tail_pick(&[
                "normal",
                "multiply",
                "screen",
                "overlay",
                "darken",
                "lighten",
                "color-dodge",
                "color-burn",
                "hard-light",
                "soft-light",
                "difference",
                "exclusion",
                "hue",
                "saturation",
                "color",
                "luminosity",
                "plus-lighter",
            ]);
            css.push(("mix-blend-mode".to_string(), m.to_string()));
        }
        if self.s.tail_chance(16) {
            css.push(("isolation".to_string(), "isolate".to_string()));
        }
        // 入れ物の外接矩形の要る箱はまだ描かない（NotYet）ので、まれに（図形の箱は M3 から描く。前からの読みを変えないため
        // 確率は前のまま、図形の箱は文書の終わりの足しで多く出す）
        if self.s.chance(6) {
            let b = self.s.pick(&["view-box", "view-box", "fill-box", "stroke-box"]);
            css.push(("transform-box".to_string(), b.to_string()));
        }
        if self.s.chance(64) {
            let decls: Vec<String> = props.iter().chain(&css).map(|(n, v)| format!("{n}: {v}")).collect();
            self.attr("style", &decls.join("; "));
        } else {
            for (n, v) in &props {
                self.attr(n, v);
            }
            if !css.is_empty() {
                let decls: Vec<String> = css.iter().map(|(n, v)| format!("{n}: {v}")).collect();
                self.attr("style", &decls.join("; "));
            }
        }
        if shape && self.s.chance(24) {
            let p = self.s.pick(&["10", "0", "100", "1e-9", "-5"]).to_string();
            self.attr("pathLength", &p);
        }
    }

    fn shape(&mut self) {
        let kind = self.s.pick(&["rect", "circle", "ellipse", "line", "polyline", "polygon", "path", "path"]);
        let _ = write!(self.out, "<{kind}");
        match kind {
            "rect" => {
                for a in ["x", "y"] {
                    let v = length(self.s);
                    self.attr(a, &v);
                }
                for a in ["width", "height"] {
                    let v = size_len(self.s);
                    self.attr(a, &v);
                }
                if self.s.chance(80) {
                    let v = size_len(self.s);
                    self.attr("rx", &v);
                }
                if self.s.chance(60) {
                    let v = self.s.pick(&["auto", "5", "-1", "1e9"]).to_string();
                    self.attr("ry", &v);
                }
            }
            "circle" => {
                for a in ["cx", "cy"] {
                    let v = length(self.s);
                    self.attr(a, &v);
                }
                let v = size_len(self.s);
                self.attr("r", &v);
            }
            "ellipse" => {
                for a in ["cx", "cy"] {
                    let v = length(self.s);
                    self.attr(a, &v);
                }
                for a in ["rx", "ry"] {
                    let v = if self.s.chance(30) { "auto".to_string() } else { size_len(self.s) };
                    self.attr(a, &v);
                }
            }
            "line" => {
                for a in ["x1", "y1", "x2", "y2"] {
                    let v = length(self.s);
                    self.attr(a, &v);
                }
            }
            "polyline" | "polygon" => {
                let v = points(self.s);
                self.attr("points", &v);
            }
            _ => {
                let v = path_data(self.s);
                self.attr("d", &v);
            }
        }
        self.common(true);
        self.out.push_str("/>");
    }

    /// 要素を 1 つ（子を持つものは深さ `depth` まで）。
    fn element(&mut self, depth: usize) {
        self.count += 1;
        let kind = if depth >= 4 || self.count > 24 { 0 } else { self.s.below(12) };
        match kind {
            0..=5 => self.shape(),
            6 if self.ids > 0 => {
                let target = self.s.below(self.ids + 1);
                let href = if self.s.chance(64) { "xlink:href" } else { "href" };
                let _ = write!(self.out, "<use {href}=\"#i{target}\"");
                for a in ["x", "y"] {
                    let v = length(self.s);
                    self.attr(a, &v);
                }
                if self.s.chance(60) {
                    for a in ["width", "height"] {
                        let v = size(self.s);
                        self.attr(a, &v);
                    }
                }
                self.common(false);
                self.out.push_str("/>");
            }
            7 => self.container("defs", depth),
            8 => self.container("symbol", depth),
            9 => self.container("svg", depth),
            10 => self.container("switch", depth),
            _ => self.container("g", depth),
        }
    }

    fn container(&mut self, kind: &str, depth: usize) {
        let _ = write!(self.out, "<{kind}");
        match kind {
            "symbol" | "svg" => {
                if self.s.chance(160) {
                    let vb = format!("{} {} {} {}", coord(self.s), coord(self.s), size(self.s), size(self.s));
                    self.attr("viewBox", &vb);
                    if self.s.chance(100) {
                        let par =
                            self.s.pick(&["none", "xMidYMid meet", "xMinYMax slice", "xMaxYMin meet"]).to_string();
                        self.attr("preserveAspectRatio", &par);
                    }
                }
                // overflow（M3 の C6 から切り取りを描く。前からの読みを変えないため確率は前のまま、切り取る入れ子は文書の
                // 終わりの足しで多く出す）
                let o = if self.s.chance(10) {
                    "hidden"
                } else if self.s.chance(64) {
                    "auto"
                } else {
                    "visible"
                }
                .to_string();
                self.attr("overflow", &o);
                if kind == "svg" {
                    for a in ["x", "y", "width", "height"] {
                        let v = length(self.s);
                        self.attr(a, &v);
                    }
                }
            }
            "switch" => {}
            _ => {}
        }
        self.common(false);
        self.out.push('>');
        for _ in 0..1 + self.s.below(4) {
            if kind == "switch" && self.s.chance(80) {
                // 条件つきの子
                let _ = write!(self.out, "<g systemLanguage=\"{}\">", self.s.pick(&["en", "ja", "x-none"]));
                self.shape();
                self.out.push_str("</g>");
            } else {
                self.element(depth + 1);
            }
        }
        let _ = write!(self.out, "</{kind}>");
    }

    /// M3 の単位 G で足した機能（画像と画像の pattern・切り取る入れ子の svg と symbol・CSS の個別の変形と図形の
    /// transform-box・グラデーションの変わり種・大きなキャンバス）を文書の終わりに書く。どれも末尾から最後に読み、決めてある種の文書のそれまでの読みを変えない。大きな
    /// キャンバスを選べばその幅と高さを返す（根の大きさは呼び手が書き換える）。
    fn extras(&mut self) -> Option<(u32, u32)> {
        if self.s.tail_chance(48) {
            for k in 0..1 + usize::from(self.s.tail() % 3) {
                self.image(k);
            }
        }
        if self.s.tail_chance(40) {
            self.viewport();
        }
        if self.s.tail_chance(40) {
            self.individual();
        }
        if self.s.tail_chance(40) {
            self.gradient();
        }
        if self.s.tail_chance(20) { Some(self.big()) } else { None }
    }

    /// グラデーションの変わり種（stop の色と不透明度の受け継ぎ・同じ位置の stop の重なり・transform-box の要る変形・href の
    /// 鎖・stop のない形と大きさ 0 の箱の代わりの色）で塗る図形。
    fn gradient(&mut self) {
        let span = self.s.span;
        let kind = self.s.tail_pick(&["linearGradient", "radialGradient"]);
        let geo = if kind == "linearGradient" {
            self.s.tail_pick(&[
                "",
                " x1=\"20%\" x2=\"80%\" y2=\"40%\"",
                " gradientUnits=\"userSpaceOnUse\" x1=\"0\" x2=\"50%\"",
            ])
        } else {
            self.s.tail_pick(&[
                "",
                " fx=\".9\" fr=\".1\"",
                " cx=\".3\" r=\".2\" fx=\".1\" fy=\".1\" fr=\".3\"",
                " r=\"0\"",
            ])
        };
        let spread = self.s.tail_pick(&["", " spreadMethod=\"reflect\"", " spreadMethod=\"repeat\""]);
        let tf = self.s.tail_pick(&[
            "",
            " gradientTransform=\"rotate(30 .5 .5)\"",
            " gradientTransform=\"rotate(30)\" style=\"transform-box: fill-box; transform-origin: center\"",
            " style=\"transform: scale(1, .5); transform-origin: 20% 0\"",
            " gradientTransform=\"matrix(0 0 0 0 0 0)\"",
        ]);
        let stops = self.s.tail_pick(&[
            "<stop offset=\"0\" stop-color=\"inherit\"/><stop offset=\".5\" stop-color=\"currentColor\" stop-opacity=\"inherit\"/><stop offset=\".5\" stop-color=\"blue\"/><stop offset=\".5\" stop-color=\"gold\"/><stop offset=\"1\" style=\"stop-color: rgba(0,0,0,.3); stop-opacity: 50%\"/>",
            "<stop offset=\".3\" stop-color=\"red\"/><stop offset=\".2\" stop-color=\"lime\"/><stop offset=\"120%\" stop-color=\"navy\"/>",
            "<stop offset=\"0\" stop-color=\"orange\"/>",
            "",
        ]);
        let chain = self.s.tail_chance(64);
        let (id, base) = if chain { ("gg3", " href=\"#gg2\"") } else { ("gg2", "") };
        let _ = write!(
            self.out,
            "<{kind} id=\"gg2\"{geo}{spread}{tf} color=\"purple\" stop-color=\"lime\" stop-opacity=\".5\">{stops}</{kind}>"
        );
        if chain {
            let _ = write!(self.out, "<linearGradient id=\"gg3\"{base} x2=\"0\" y2=\"1\"/>");
        }
        let fb = self.s.tail_pick(&["", " teal", " none"]);
        let (x, y) = (self.s.tail_num(span * 0.4), self.s.tail_num(span * 0.4));
        let shape = self.s.tail_pick(&["rect", "line", "rect", "circle"]);
        let _ = match shape {
            "line" => write!(
                self.out,
                "<line x1=\"{x}\" y1=\"{y}\" x2=\"{}\" y2=\"{y}\" stroke=\"url(#{id}){fb}\" stroke-width=\"4\"/>",
                x + span * 0.5
            ),
            "circle" => write!(
                self.out,
                "<circle cx=\"{x}\" cy=\"{y}\" r=\"{}\" fill=\"url(#{id}){fb}\" color=\"red\"/>",
                span * 0.3
            ),
            _ => write!(
                self.out,
                "<rect x=\"{x}\" y=\"{y}\" width=\"{}\" height=\"{}\" fill=\"url(#{id}){fb}\" stroke=\"url(#{id})\" stroke-width=\"2\"/>",
                span * 0.5,
                span * 0.3
            ),
        };
    }

    /// 画像（ファズのデコーダ `image/x-sumie-fuzz` の data: の URL。頭の 3 バイトは幅・高さ・振る舞い：0 はふつう、4 は乗算済みに
    /// 整えない、6 は大きい画像、1・3・7 は大きさを読む所の誤り・上限・幅 0、2・5・8 は画素を読む所の誤り・未対応・上限。
    /// `sumie::fuzzing::FuzzDecoder`）。1 つ目には id を付け、use でも参照する。
    fn image(&mut self, k: usize) {
        let span = self.s.span;
        // 誤りの振る舞いは文書全体を断るものがあるので、まれに（描く段まで届く割合を保つ）
        let modes: &[u8] = if self.s.tail_chance(16) { &[1, 2, 3, 5, 8] } else { &[0, 0, 0, 0, 4, 4, 6, 7] };
        let mode = *modes.get(usize::from(self.s.tail()) % modes.len()).unwrap_or(&0);
        let mut body = vec![self.s.tail(), self.s.tail(), mode];
        for _ in 0..4 + usize::from(self.s.tail() % 13) {
            body.push(self.s.tail());
        }
        let href = format!("data:image/x-sumie-fuzz;base64,{}", crate::png_stored::base64(&body));
        let _ = write!(self.out, "<image href=\"{href}\"");
        if k == 0 {
            self.attr("id", "gimg");
        }
        let (x, y) = (self.s.tail_num(span * 0.8) - span * 0.05, self.s.tail_num(span * 0.8) - span * 0.05);
        self.attr("x", &format!("{x}"));
        self.attr("y", &format!("{y}"));
        // 大きさ：たいていは両方、ときどき片方か書かない（画像の大きさで決まる auto）
        match self.s.tail() % 8 {
            0 => {}
            1 => {
                let w = self.s.tail_num(span * 0.6) + 1.0;
                self.attr("width", &format!("{w}"));
            }
            _ => {
                let (w, h) = (self.s.tail_num(span * 0.6) + 1.0, self.s.tail_num(span * 0.6) + 1.0);
                self.attr("width", &format!("{w}"));
                self.attr("height", &format!("{h}"));
            }
        }
        let par = self.s.tail_pick(&["", "none", "xMidYMid slice", "xMaxYMin meet", "xMinYMid slice", "none"]);
        if !par.is_empty() {
            self.attr("preserveAspectRatio", par);
        }
        let mut style = Vec::new();
        if self.s.tail_chance(64) {
            let r = self.s.tail_pick(&["pixelated", "crisp-edges", "optimizeSpeed", "smooth", "optimizeQuality"]);
            style.push(format!("image-rendering: {r}"));
        }
        if self.s.tail_chance(32) {
            let m = self.s.tail_pick(&["multiply", "screen", "difference", "luminosity"]);
            style.push(format!("mix-blend-mode: {m}"));
        }
        if !style.is_empty() {
            self.attr("style", &style.join("; "));
        }
        if self.s.tail_chance(64) {
            let t = self.s.tail_pick(&[
                "rotate(25 20 20)",
                "scale(0.5)",
                "matrix(1 0.3 -0.2 1 3 4)",
                "translate(0.5 0.25)",
                "scale(-1 1) translate(-60 0)",
                "scale(3)",
                "skewX(30)",
            ]);
            self.attr("transform", t);
        }
        if self.s.tail_chance(48) {
            let o = self.s.tail_pick(&[".6", ".3", ".95"]);
            self.attr("opacity", o);
        }
        if self.s.tail_chance(32) {
            let c = self.s.tail_pick(&["url(#gc)", "inset(10% 5%)", "circle(40%)", "url(#gm)"]);
            if c == "url(#gm)" {
                self.attr("mask", c);
            } else {
                self.attr("clip-path", c);
            }
        }
        self.out.push_str("/>");
        if k == 0 && self.s.tail_chance(64) {
            let (x, y) = (self.s.tail_num(span * 0.5), self.s.tail_num(span * 0.5));
            let _ = write!(self.out, "<use href=\"#gimg\" x=\"{x}\" y=\"{y}\" opacity=\".7\"/>");
        }
        // 画像を入れた pattern（縮めて描くタイルの段の選び方・最近傍。塗りと線の両方で同じ pattern を使う形も）
        if k == 0 && self.s.tail_chance(64) {
            let (tw, th) = (2.0 + self.s.tail_num(span * 0.3), 2.0 + self.s.tail_num(span * 0.3));
            let pt = self.s.tail_pick(&[
                "",
                " patternTransform=\"scale(0.3)\"",
                " patternTransform=\"rotate(20) scale(0.45 0.2)\"",
                " patternTransform=\"scale(2.5)\"",
                " patternTransform=\"skewX(20) scale(0.7)\"",
            ]);
            let r = self.s.tail_pick(&[
                "",
                " style=\"image-rendering: pixelated\"",
                " style=\"image-rendering: optimizeSpeed\"",
            ]);
            let par = self.s.tail_pick(&["none", "xMidYMid slice", "xMinYMin meet"]);
            let stroke = if self.s.tail_chance(96) { " stroke=\"url(#gpimg)\" stroke-width=\"3\"" } else { "" };
            let (w, h) = (self.s.tail_num(span * 0.8) + 1.0, self.s.tail_num(span * 0.8) + 1.0);
            let _ = write!(
                self.out,
                "<pattern id=\"gpimg\" patternUnits=\"userSpaceOnUse\" width=\"{tw}\" height=\"{th}\"{pt}><image href=\"{href}\" width=\"{tw}\" height=\"{th}\" preserveAspectRatio=\"{par}\"{r}/></pattern><rect x=\"1\" y=\"2\" width=\"{w}\" height=\"{h}\" fill=\"url(#gpimg)\"{stroke}/>"
            );
        }
    }

    /// 中身が箱からはみ出す、切り取る入れ子の svg か symbol と use（overflow・viewBox・preserveAspectRatio・効果との組）。
    fn viewport(&mut self) {
        let span = self.s.span;
        let overflow = self.s.tail_pick(&["hidden", "hidden", "auto", "visible", "scroll", "clip"]);
        let vb = self.s.tail_pick(&["0 0 20 20", "-5 -5 10 30", "0 0 40 10", "", "0 0 20 20"]);
        let par = self.s.tail_pick(&["none", "xMidYMid meet", "xMinYMax slice", "xMaxYMid slice"]);
        let fills = ["teal", "crimson", "#0a0", "rgba(0,0,255,.6)", "url(#grad) gold"];
        let c1 = self.s.tail_pick(&fills);
        let c2 = self.s.tail_pick(&fills);
        let sw = self.s.tail_pick(&["0.5", "2", "0.8", "4"]);
        // 2 段目の入れ子（自分も切る）
        let inner = if self.s.tail_chance(64) {
            "<svg x=\"5\" y=\"5\" width=\"10\" height=\"10\" viewBox=\"0 0 4 4\" overflow=\"hidden\"><circle cx=\"4\" cy=\"4\" r=\"3\" fill=\"navy\"/></svg>"
        } else {
            ""
        };
        let content = format!(
            "<rect x=\"-4\" y=\"-4\" width=\"18\" height=\"30\" fill=\"{c1}\"/><circle cx=\"15\" cy=\"10\" r=\"12\" fill=\"{c2}\" fill-opacity=\".7\"/><path d=\"M-5 25L30 -5\" stroke=\"black\" stroke-width=\"{sw}\" fill=\"none\"/>{inner}"
        );
        let box_attrs = |s: &mut Src<'_>| {
            let pct = s.tail_chance(32);
            let (x, y) = (s.tail_num(span * 0.5), s.tail_num(span * 0.5));
            let (w, h) = (s.tail_num(span * 0.6) + 1.0, s.tail_num(span * 0.6) + 1.0);
            if pct {
                format!(" x=\"{x}\" y=\"{y}\" width=\"50%\" height=\"40%\"")
            } else {
                format!(" x=\"{x}\" y=\"{y}\" width=\"{w}\" height=\"{h}\"")
            }
        };
        let fit =
            if vb.is_empty() { String::new() } else { format!(" viewBox=\"{vb}\" preserveAspectRatio=\"{par}\"") };
        // 効果（自分の群が切り取りの外側にある組）
        let fx = self.s.tail_pick(&[
            "",
            "",
            " opacity=\".6\"",
            " clip-path=\"url(#gc)\"",
            " mask=\"url(#gm)\"",
            " style=\"mix-blend-mode: multiply\"",
            " transform=\"rotate(15 20 20)\"",
        ]);
        if self.s.tail_chance(128) {
            let b = box_attrs(self.s);
            let _ = write!(self.out, "<svg{b}{fit} overflow=\"{overflow}\"{fx}>{content}</svg>");
        } else {
            let n = self.ids;
            self.ids += 1;
            // overflow を style に書く形も
            let o = if self.s.tail_chance(64) {
                format!(" style=\"overflow: {overflow}\"")
            } else {
                format!(" overflow=\"{overflow}\"")
            };
            let _ = write!(self.out, "<symbol id=\"gsym{n}\"{fit}{o}>{content}</symbol>");
            let b = if self.s.tail_chance(160) { box_attrs(self.s) } else { String::new() };
            let _ = write!(self.out, "<use href=\"#gsym{n}\"{b}{fx}/>");
        }
    }

    /// CSS の個別の変形（translate・rotate・scale。3 次元の値も）と transform-origin・図形の transform-box（外接矩形・線の箱）。
    /// ときどき個別の変形を持つ群で包む（群の箱は view-box）。
    fn individual(&mut self) {
        let span = self.s.span;
        let h = span / 2.0;
        let kind = self.s.tail_pick(&["rect", "circle", "path", "ellipse", "line", "polygon"]);
        let geom = match kind {
            "rect" => format!("x=\"{}\" y=\"{}\" width=\"{h}\" height=\"{}\"", h * 0.4, h * 0.5, h * 0.6),
            "circle" => format!("cx=\"{h}\" cy=\"{}\" r=\"{}\"", h * 0.8, h * 0.3),
            "ellipse" => format!("cx=\"{}\" cy=\"{h}\" rx=\"{}\" ry=\"{}\"", h * 1.1, h * 0.5, h * 0.2),
            "line" => format!("x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\"", h * 0.2, h * 0.3, h * 1.6, h * 1.2),
            "polygon" => format!("points=\"{h},{} {},{} {},{}\"", h * 0.2, h * 1.7, h * 1.5, h * 0.3, h * 1.4),
            _ => format!("d=\"M{} {}Q{h} {} {} {}T{} {}\"", h * 0.2, h, h * 1.9, h * 1.6, h, h * 1.8, h * 0.4),
        };
        let mut decls = Vec::new();
        if self.s.tail_chance(160) {
            let v = self.s.tail_pick(&["3px 4px", "10% 0", "-5px", "2px 3px 4px", "0", "20%"]);
            decls.push(format!("translate: {v}"));
        }
        if self.s.tail_chance(160) {
            let v = self.s.tail_pick(&["20deg", "-45deg", "0.25turn", "z 30deg", "x 40deg", "1 1 0 30deg", "0deg"]);
            decls.push(format!("rotate: {v}"));
        }
        if self.s.tail_chance(128) {
            let v = self.s.tail_pick(&["1.5", "0.5 2", "-1 1", "2 2 1", "0", "120%"]);
            decls.push(format!("scale: {v}"));
        }
        if self.s.tail_chance(128) {
            let v = self.s.tail_pick(&["center", "50% 50%", "left top", "10px 5px", "right bottom", "25% 75% 3px"]);
            decls.push(format!("transform-origin: {v}"));
        }
        if self.s.tail_chance(160) {
            let v = self.s.tail_pick(&["fill-box", "stroke-box", "view-box", "content-box", "border-box", "fill-box"]);
            decls.push(format!("transform-box: {v}"));
        }
        if self.s.tail_chance(64) {
            let v = self.s.tail_pick(&["rotate(10deg)", "translate(2px, 3px) scale(1.2)", "none", "perspective(50px)"]);
            decls.push(format!("transform: {v}"));
        }
        let fill = self.s.tail_pick(&["orange", "none", "url(#grad) purple", "#36c"]);
        let stroke = if self.s.tail_chance(128) || kind == "line" {
            let w = self.s.tail_pick(&["0.5", "3", "1", "6"]);
            format!(" stroke=\"navy\" stroke-width=\"{w}\"")
        } else {
            String::new()
        };
        let shape = format!("<{kind} {geom} fill=\"{fill}\"{stroke} style=\"{}\"/>", decls.join("; "));
        if self.s.tail_chance(64) {
            let g = self.s.tail_pick(&[
                "rotate: 15deg; transform-origin: 30% 40%",
                "translate: 5px 2px; scale: 0.8",
                "scale: 1 -1; translate: 0 -20%",
                "rotate: y 50deg",
            ]);
            let _ = write!(self.out, "<g style=\"{g}\">{shape}</g>");
        } else {
            self.out.push_str(&shape);
        }
    }

    /// 大きなキャンバス（256 のタイルをいくつもまたぐ）の、タイルの継ぎ目をまたぐ細い線と層。根の viewBox は外す（座標は
    /// 画素）。
    fn big(&mut self) -> (u32, u32) {
        let (w, h) = match self.s.tail() % 4 {
            0 => (600u32, 520u32),
            1 => (520, 300),
            2 => (1030, 270),
            _ => (300, 600),
        };
        let (wf, hf) = (f64::from(w), f64::from(h));
        let y = self.s.tail_pick(&["254", "254.5", "255", "253.75", "508.5", "127.25"]);
        let x = self.s.tail_pick(&["254", "254.5", "255.25", "508", "253.5"]);
        let sw = self.s.tail_pick(&["0.5", "1", "0.3", "0.8", "0.05", "2"]);
        let cap = self.s.tail_pick(&["butt", "round", "square"]);
        let dash = if self.s.tail_chance(96) {
            let d = self.s.tail_pick(&["3 2", "0.3 0.2", "10", "0 0.7", "5 0.01", "1 2 3"]);
            format!(" stroke-dasharray=\"{d}\"")
        } else {
            String::new()
        };
        let _ = write!(
            self.out,
            "<path d=\"M0 {y}H{w}M{x} 0V{h}M3 5L{} {}M{w} 0Q{} {h} 0 {}\" fill=\"none\" stroke=\"#333\" stroke-width=\"{sw}\" stroke-linecap=\"{cap}\"{dash}/>",
            wf - 3.0,
            hf - 5.0,
            wf / 2.0,
            hf / 2.0
        );
        if self.s.tail_chance(160) {
            let op = self.s.tail_pick(&[".5", ".8", ".25"]);
            let fx = self.s.tail_pick(&[
                "",
                " style=\"mix-blend-mode: multiply\"",
                " style=\"isolation: isolate\"",
                " clip-path=\"circle(30%)\"",
                " mask=\"url(#gm)\"",
            ]);
            let (rx, ry) = (200.0 + self.s.tail_num(60.0), 200.0 + self.s.tail_num(60.0));
            let r = 10.0 + self.s.tail_num(60.0);
            let _ = write!(
                self.out,
                "<g opacity=\"{op}\"{fx}><rect x=\"{rx}\" y=\"{ry}\" width=\"{}\" height=\"{}\" fill=\"teal\"/><circle cx=\"254\" cy=\"254\" r=\"{r}\" fill=\"orange\" stroke=\"navy\" stroke-width=\"{sw}\"/></g>",
                r * 2.0,
                r * 1.5
            );
        }
        (w, h)
    }
}

/// バイト列から、整った SVG のバイト列を作る（キャンバスは 128 × 128 以内）。
pub fn svg(data: &[u8]) -> Vec<u8> {
    let mut src = Src { d: data, i: 0, j: 0, span: 100.0 };
    let mut g = Gen { s: &mut src, ids: 0, count: 0, out: String::new() };
    let wn = *[16u32, 32, 64, 100, 128, 50, 20].get(g.s.below(7)).unwrap_or(&64);
    let hn = *[16u32, 32, 64, 100, 128, 40, 25].get(g.s.below(7)).unwrap_or(&64);
    // 座標と大きさは短い辺に合わせる（長い辺に合わせると、細長いキャンバスで図形が短い辺の外に出る）
    g.s.span = f64::from(wn.min(hn));
    // 根の大きさ：たいていは px、まれに % か書かない（viewBox か中身で決まる大きさ。ADR-58）
    let size_attrs = match g.s.below(10) {
        0 => String::new(),
        1 => " width=\"100%\" height=\"100%\"".to_string(),
        _ => format!(" width=\"{wn}\" height=\"{hn}\""),
    };
    g.out.push_str("<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\"");
    // 根の大きさと viewBox の位置（大きなキャンバスを選べば、終わりに書き換える）
    let size_at = g.out.len();
    g.out.push_str(&size_attrs);
    if g.s.chance(100) {
        // 原点は 0 の近く、大きさはキャンバスの 0.5〜2 倍（中身がキャンバスに入るように）
        let k = *[0.5f64, 1.0, 1.0, 2.0].get(g.s.below(4)).unwrap_or(&1.0);
        let (ox, oy) = (f64::from(g.s.byte() % 9) - 4.0, f64::from(g.s.byte() % 9) - 4.0);
        let vb = format!("{ox} {oy} {} {}", f64::from(wn) * k, f64::from(hn) * k);
        g.attr("viewBox", &vb);
        let par = g.s.pick(&["none", "xMidYMid meet", "xMinYMax slice", "xMaxYMin meet"]).to_string();
        g.attr("preserveAspectRatio", &par);
    }
    let size_end = g.out.len();
    if g.s.chance(30) {
        // 根の変形（SVG 2）
        let t = transform(g.s);
        g.attr("transform", &t);
    }
    if g.s.chance(40) {
        let c = color(g.s);
        let style = if g.s.chance(128) { format!("background-color: {c}") } else { format!("background: {c}") };
        g.attr("style", &style);
    }
    g.out.push('>');
    // clipPath と mask の参照先（M3 の C2 から描く。選択は末尾から読み、決めてある種の文書を変えない）
    if g.s.tail_chance(64) {
        let h = g.s.span / 2.0;
        let obb = g.s.tail_chance(96);
        let rule = g.s.tail_pick(&["nonzero", "evenodd"]);
        let kids = if obb {
            "<circle cx=\".5\" cy=\".5\" r=\".4\"/><rect width=\".5\" height=\"1\"/>".to_string()
        } else {
            format!("<circle cx=\"{h}\" cy=\"{h}\" r=\"{}\"/><rect width=\"{h}\" height=\"{}\"/>", h * 0.8, h * 2.0)
        };
        let units = if obb { " clipPathUnits=\"objectBoundingBox\"" } else { "" };
        let mtype = g.s.tail_pick(&["luminance", "alpha", "luminance"]);
        let interp = g.s.tail_pick(&["sRGB", "linearRGB", "auto"]);
        let munits = g.s.tail_pick(&["objectBoundingBox", "userSpaceOnUse"]);
        // 入れ子の形：clipPath 自身の clip-path・子の clip-path と use・mask の中の群と混ぜ方と clip・不透明度の群の中の型紙
        // 自身の clip-path：和の型・引けない・子ごとの型（子 43）の鎖（ADR-125）
        let own = if g.s.tail_chance(96) {
            g.s.tail_pick(&[" clip-path=\"url(#gc2)\"", " clip-path=\"url(#nothere)\"", " clip-path=\"url(#gc3)\""])
        } else {
            ""
        };
        let child = if g.s.tail_chance(96) {
            format!("<rect width=\"{h}\" height=\"{h}\" clip-path=\"url(#gc2)\"/><use href=\"#i0\"/>")
        } else {
            String::new()
        };
        // mask の中身の頭に入れ子の型紙を置き、参照する（型紙の中の型紙を写しごとに飛ばす。2 回目のレビュー）
        let head = if g.s.tail_chance(128) {
            format!(
                "<mask id=\"gn\"><mask id=\"go\"><rect width=\"{h}\" height=\"{h}\" fill=\"#fff\"/></mask><rect width=\"{}\" height=\"{}\" fill=\"#ccc\" mask=\"url(#go)\"/></mask><rect width=\"{}\" height=\"{h}\" fill=\"#fff\" mask=\"url(#gn)\"/>",
                h * 2.0,
                h * 2.0,
                h * 2.0
            )
        } else {
            String::new()
        };
        let inner = if g.s.tail_chance(128) {
            format!(
                "<g opacity=\".7\"><rect width=\"{}\" height=\"{h}\" fill=\"#fff\" style=\"mix-blend-mode:multiply\" clip-path=\"url(#gc2)\"/></g>",
                h * 1.5
            )
        } else {
            String::new()
        };
        let wrap = g.s.tail_chance(64);
        if wrap {
            g.out.push_str("<g opacity=\".5\">");
        }
        // display: none の g の中の型紙も使う（3 回目のレビュー。ADR-126）
        let hide = g.s.tail_chance(96);
        if hide {
            g.out.push_str("<g display=\"none\">");
        }
        let _ = write!(
            g.out,
            "<defs><clipPath id=\"gc2\"><circle cx=\"{h}\" cy=\"{h}\" r=\"{}\"/></clipPath><clipPath id=\"gc3\"><rect width=\"{}\" height=\"{}\"/>{}</clipPath><clipPath id=\"gc\"{units}{own} clip-rule=\"{rule}\">{kids}{child}</clipPath><mask id=\"gm\" maskUnits=\"{munits}\" style=\"mask-type: {mtype}\" color-interpolation=\"{interp}\">{head}<rect width=\"{}\" height=\"{h}\" fill=\"#fff\"/><circle cx=\"{h}\" cy=\"{h}\" r=\"{h}\" fill=\"#888\" fill-opacity=\".6\"/>{inner}</mask></defs>",
            h * 1.2,
            h * 2.0,
            h * 2.0,
            "<rect x=\"-9\" width=\"1\" height=\"1\"/>".repeat(42),
            h * 2.0
        );
        if hide {
            g.out.push_str("</g>");
        }
        if wrap {
            g.out.push_str("</g>");
        }
    }
    if g.s.chance(24) {
        // グラデーションの参照先（M3 の C3 から描く。選択は末尾から読み、決めてある種の文書を変えない）
        let v = g
            .s
            .tail_pick(&[
                "<defs><linearGradient id=\"grad\"><stop offset=\"0\" stop-color=\"red\"/></linearGradient></defs>",
                "<defs><linearGradient id=\"grad\" x1=\"0.1\" y1=\"0.2\" x2=\"0.6\" y2=\"0.9\" spreadMethod=\"reflect\" gradientTransform=\"rotate(20 .5 .5)\"><stop offset=\"0\" stop-color=\"red\"/><stop offset=\"0.4\" stop-color=\"lime\" stop-opacity=\".5\"/><stop offset=\"1\" stop-color=\"blue\"/></linearGradient></defs>",
                "<defs><radialGradient id=\"grad\" cx=\"0.4\" cy=\"0.5\" r=\"0.3\" fx=\"0.9\" fy=\"0.5\" fr=\"0.05\" spreadMethod=\"repeat\"><stop offset=\"0\" stop-color=\"orange\"/><stop offset=\"1\" stop-color=\"navy\" stop-opacity=\"0.7\"/></radialGradient></defs>",
                "<defs><linearGradient id=\"base\" gradientUnits=\"userSpaceOnUse\" x1=\"0\" x2=\"50%\" color-interpolation=\"linearRGB\"><stop offset=\"0\" stop-color=\"currentColor\" color=\"purple\"/><stop offset=\"60%\" stop-color=\"yellow\"/></linearGradient><linearGradient id=\"grad\" href=\"#base\" y2=\"30%\" color-interpolation=\"linearRGB\"/></defs>",
            ])
            .to_string();
        g.out.push_str(&v);
    }
    if g.s.chance(64) {
        g.out.push_str("<style>");
        for _ in 0..1 + g.s.below(3) {
            let sel =
                g.s.pick(&["rect", "circle", "path", ".a", ".b", "#i1", "g > *", ":first-child", "*"]).to_string();
            let props = paint_props(g.s);
            let mut decls: Vec<String> = props.iter().map(|(n, v)| format!("{n}: {v}")).collect();
            // 影の木の文脈だけで効きうる CSS の clip-path（ADR-125）
            if g.s.tail_chance(64) {
                decls.push("clip-path: url(#gc)".to_string());
            }
            let _ = write!(g.out, "{sel} {{ {} }}", decls.join("; "));
        }
        g.out.push_str("</style>");
    }
    // 根の直下に図形を 1 つは置く（defs・symbol の中だけの、何も描かない文書ばかりにしない）
    g.count += 1;
    g.shape();
    while g.count < 24 {
        g.element(0);
        if g.s.done() || g.s.chance(40) {
            break;
        }
    }
    // pattern の参照先（M3 の C4 から描く。末尾から最後に読み、決めてある種の文書のそれまでの読みを変えない。グラデーションの
    // grad があれば文書の順でそちらが勝つ）
    if g.s.tail_chance(24) {
        let v = g
            .s
            .tail_pick(&[
                "<defs><pattern id=\"grad\" patternUnits=\"userSpaceOnUse\" width=\"7\" height=\"5\"><rect width=\"4\" height=\"3\" fill=\"teal\"/></pattern></defs>",
                "<defs><pattern id=\"grad\" width=\".3\" height=\".25\" viewBox=\"0 0 10 10\" preserveAspectRatio=\"xMinYMid slice\" patternTransform=\"rotate(25) scale(1.5)\"><circle cx=\"5\" cy=\"5\" r=\"4\" fill=\"crimson\" opacity=\".7\"/></pattern></defs>",
                "<defs><pattern id=\"pin\" patternUnits=\"userSpaceOnUse\" width=\"3\" height=\"3\"><rect width=\"2\" height=\"2\" fill=\"gold\"/></pattern><pattern id=\"pbase\" patternContentUnits=\"objectBoundingBox\" width=\".5\" height=\".5\"><rect width=\".4\" height=\".4\" fill=\"url(#pin) black\"/></pattern><pattern id=\"grad\" href=\"#pbase\" x=\"0.1\"/></defs>",
            ])
            .to_string();
        g.out.push_str(&v);
    }
    // marker の参照先（M3 の C5 から描く。末尾から最後に読む）
    if g.s.tail_chance(24) {
        let v = g
            .s
            .tail_pick(&[
                "<defs><marker id=\"gk\" viewBox=\"0 0 10 10\" refX=\"5\" refY=\"5\" markerWidth=\"6\" markerHeight=\"6\" orient=\"auto\"><path d=\"M0 0L10 5L0 10z\" fill=\"context-stroke\"/></marker></defs>",
                "<defs><marker id=\"gk\" markerWidth=\"12\" markerHeight=\"8\" markerUnits=\"userSpaceOnUse\" orient=\"auto-start-reverse\" overflow=\"visible\" opacity=\".6\"><circle cx=\"3\" cy=\"3\" r=\"5\" fill=\"url(#grad) orange\"/></marker></defs>",
                "<defs><marker id=\"gk\" viewBox=\"0 0 4 4\" preserveAspectRatio=\"xMidYMid slice\" markerWidth=\"3\" markerHeight=\"5\" refX=\"2\" refY=\"2\" orient=\"45deg\" clip-path=\"url(#gc)\"><rect width=\"4\" height=\"4\" fill=\"context-fill\" mask=\"url(#gm)\"/></marker></defs>",
                // 入れ子の marker（鎖・文脈の塗りの受け渡し・自分への輪・use の中身が受け継ぐ輪。入れ子の marker の単位）
                "<defs><marker id=\"gk2\" markerUnits=\"userSpaceOnUse\" overflow=\"visible\" orient=\"auto\"><rect width=\"2\" height=\"2\" fill=\"context-stroke\" opacity=\".8\"/></marker><marker id=\"gk\" viewBox=\"0 0 10 10\" refX=\"5\" refY=\"5\" markerWidth=\"8\" markerHeight=\"8\" orient=\"auto\"><path d=\"M0 0L10 5L0 10z\" fill=\"red\" stroke=\"context-fill\" marker-start=\"url(#gk2)\" marker-mid=\"url(#gk2)\" marker-end=\"url(#gk)\"/></marker></defs>",
                "<defs><path id=\"gku\" d=\"M0 0L4 2L0 4\" fill=\"none\" stroke=\"blue\"/><marker id=\"gk\" markerUnits=\"userSpaceOnUse\" overflow=\"visible\" opacity=\".7\"><use href=\"#gku\" marker-mid=\"url(#gk)\"/><g opacity=\".5\"><use href=\"#gku\" x=\"3\" marker-end=\"url(#gk)\"/></g></marker></defs>",
            ])
            .to_string();
        g.out.push_str(&v);
    }
    // M3 の単位 G の足し（画像・切り取る入れ子の svg・個別の変形・大きなキャンバス。末尾から最後に読む）
    if let Some((w, h)) = g.extras() {
        g.out.replace_range(size_at..size_end, &format!(" width=\"{w}\" height=\"{h}\""));
    }
    g.out.push_str("</svg>");
    g.out.into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deterministic_and_well_formed() {
        let mut rng = crate::chacha::ChaCha::from_u64(7);
        // 文書の終わりに足す機能（M3 の単位 G）がそれぞれ出る
        let feats = [
            "<image",
            "<pattern id=\"gpimg\"",
            "overflow=\"hidden\">",
            "<symbol id=\"gsym",
            "translate:",
            "id=\"gg2\"",
            "stroke=\"#333\"",
        ];
        let mut seen = [0usize; 7];
        for _ in 0..200 {
            let mut data = vec![0u8; 400];
            rng.fill(&mut data);
            let a = svg(&data);
            assert_eq!(a, svg(&data));
            let text = String::from_utf8(a).unwrap();
            assert!(text.starts_with("<svg ") && text.ends_with("</svg>"), "{text}");
            for (k, f) in feats.iter().enumerate() {
                seen[k] += usize::from(text.contains(f));
            }
            // 大きなキャンバスは根の大きさを書き換え、viewBox を外す
            if text.contains("stroke=\"#333\"") {
                let root = text.split('>').next().unwrap_or("");
                assert!(!root.contains("viewBox") && !root.contains("width=\"100%\""), "{root}");
            }
            // 1 つの要素の属性の名前が重ならない（重なると XML として壊れる）
            for tag in text.split('<').filter(|t| !t.starts_with('/') && !t.is_empty()) {
                let head = tag.split('>').next().unwrap_or("");
                let mut names: Vec<&str> = head
                    .split('"')
                    .step_by(2)
                    .filter_map(|p| p.trim().rsplit(' ').next())
                    .filter(|n| n.ends_with('='))
                    .collect();
                let before = names.len();
                names.sort_unstable();
                names.dedup();
                assert_eq!(names.len(), before, "属性が重なる：{head}");
            }
            // 開くタグと閉じるタグの数が合う（子を持つ要素）
            for tag in ["g", "defs", "symbol", "switch", "style"] {
                assert_eq!(
                    text.matches(&format!("<{tag}")).count(),
                    text.matches(&format!("</{tag}>")).count(),
                    "{tag}：{text}"
                );
            }
        }
        assert!(seen.iter().all(|&n| n >= 2), "{feats:?} {seen:?}");
        // 空でも文書
        assert!(svg(&[]).starts_with(b"<svg "));
    }
}
