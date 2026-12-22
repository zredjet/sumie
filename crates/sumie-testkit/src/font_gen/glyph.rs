//! 輪郭の表（`glyf`・`loca`・`CFF `）の組み立て（M5 の単位 G）。
//!
//! - [`simple`]・[`composite`]：`glyf` の 1 字形。[`FontBuilder::with_glyf`] が並べて `loca` を作る
//! - [`charstring`]：Type 2 の命令の並びを、命令の名前と数の文字列から作る
//! - [`Cff`]：`CFF ` の表

use super::{Be, FontBuilder};

/// 輪郭の点（x, y, 曲線の上か）。
pub type Pt = (i16, i16, bool);

/// 単純な字形。旗は短い書き方（1 バイトの差・同じ値・くり返し）を使える所で使う。
pub fn simple(contours: &[&[Pt]]) -> Vec<u8> {
    let points: Vec<Pt> = contours.iter().flat_map(|c| c.iter().copied()).collect();
    let mut b = Be::new().i16(i16::try_from(contours.len()).expect("輪郭の数")).bytes(&bbox(&points));
    let mut end = 0;
    for c in contours {
        end += c.len();
        // 点のない輪郭は、前の終わりと同じ数になる（1 本目なら −1 の 65,535）
        b = b.u16(u16::try_from(end).expect("点の数").wrapping_sub(1));
    }
    b = b.u16(0); // 命令の長さ
    let (mut flags, mut xs, mut ys) = (Vec::<u8>::new(), Be::new(), Be::new());
    let (mut px, mut py) = (0i16, 0i16);
    for &(x, y, on) in &points {
        let mut flag = u8::from(on);
        let mut axis = |d: i32, short: u8, same: u8, out: &mut Be| {
            let v = core::mem::take(out);
            *out = if d == 0 {
                flag |= same;
                v
            } else if d.abs() < 256 {
                flag |= short | if d > 0 { same } else { 0 };
                v.u8(u8::try_from(d.abs()).expect("短い差"))
            } else {
                v.i16(i16::try_from(d).expect("差は i16"))
            };
        };
        axis(i32::from(x) - i32::from(px), 2, 16, &mut xs);
        axis(i32::from(y) - i32::from(py), 4, 32, &mut ys);
        (px, py) = (x, y);
        flags.push(flag);
    }
    let mut k = 0;
    while k < flags.len() {
        let run = flags[k..].iter().take(256).take_while(|&&f| f == flags[k]).count();
        b = if run > 2 {
            b.u8(flags[k] | 8).u8(u8::try_from(run - 1).expect("256 まで"))
        } else {
            b.bytes(&flags[k..k + run])
        };
        k += run;
    }
    b.bytes(&xs.0).bytes(&ys.0).0
}

/// 点の外接矩形（`glyf` の頭の xMin・yMin・xMax・yMax。点がなければ 0）。
fn bbox(points: &[Pt]) -> Vec<u8> {
    let (xs, ys) = (points.iter().map(|p| p.0), points.iter().map(|p| p.1));
    let of = |v: Option<i16>| v.unwrap_or(0);
    let sides = [of(xs.clone().min()), of(ys.clone().min()), of(xs.max()), of(ys.max())];
    sides.iter().fold(Be::new(), |b, &v| b.i16(v)).0
}

/// 複合の字形の部品。
#[derive(Debug, Clone, Default)]
pub struct Part {
    pub glyph: u16,
    /// 引数の大きさ・行列の形・続きの印のほかに立てる旗
    pub flags: u16,
    /// ずらし（`anchor` なら、親の点と部品の点の番号）
    pub args: (i32, i32),
    pub anchor: bool,
    /// F2DOT14 の行列（0・1・2・4 個）
    pub matrix: Vec<i16>,
}

/// 部品の旗。
pub const SCALED_OFFSET: u16 = 0x0800;
pub const UNSCALED_OFFSET: u16 = 0x1000;
pub const USE_MY_METRICS: u16 = 0x0200;

impl Part {
    /// (x, y) に置く部品。
    pub fn at(glyph: u16, x: i32, y: i32) -> Part {
        Part { glyph, args: (x, y), ..Part::default() }
    }

    /// 親の `parent` 番の点に、部品の `child` 番の点を合わせる部品。
    pub fn anchored(glyph: u16, parent: i32, child: i32) -> Part {
        Part { glyph, args: (parent, child), anchor: true, ..Part::default() }
    }

    pub fn matrix(mut self, m: &[i16]) -> Part {
        self.matrix = m.to_vec();
        self
    }

    pub fn flags(mut self, flags: u16) -> Part {
        self.flags |= flags;
        self
    }
}

/// 複合の字形（頭の箱は `bbox`。xMin が左の余白との差に効く）。
pub fn composite(bbox: [i16; 4], parts: &[Part]) -> Vec<u8> {
    let mut b = bbox.iter().fold(Be::new().i16(-1), |b, &v| b.i16(v));
    for (k, p) in parts.iter().enumerate() {
        let small = if p.anchor { 0..=255 } else { -128..=127 };
        let words = !small.contains(&p.args.0) || !small.contains(&p.args.1);
        let shape = match p.matrix.len() {
            0 => 0,
            1 => 0x0008,
            2 => 0x0040,
            4 => 0x0080,
            n => panic!("行列の数 {n}"),
        };
        let more = if k + 1 < parts.len() { 0x0020 } else { 0 };
        let xy = if p.anchor { 0 } else { 0x0002 };
        b = b.u16(p.flags | u16::from(words) | xy | more | shape).u16(p.glyph);
        for v in [p.args.0, p.args.1] {
            // 正負の別は旗で決まる。ここでは下の桁だけを書く
            let bytes = v.to_be_bytes();
            b = b.bytes(if words { &bytes[2..] } else { &bytes[3..] });
        }
        b = p.matrix.iter().fold(b, |b, &v| b.i16(v));
    }
    b.0
}

impl FontBuilder {
    /// 字形の並びから `glyf` と `loca` を作る（`long` なら 4 バイトの位置）。
    pub fn with_glyf(mut self, glyphs: &[Vec<u8>], long: bool) -> FontBuilder {
        let (mut glyf, mut loca) = (Be::new(), Be::new());
        let mark = |loca: Be, at: usize| {
            if long {
                loca.u32(u32::try_from(at).expect("位置"))
            } else {
                loca.u16(u16::try_from(at / 2).expect("位置"))
            }
        };
        for g in glyphs {
            loca = mark(loca, glyf.len());
            glyf = glyf.bytes(g).pad4();
        }
        loca = mark(loca, glyf.len());
        // 空の表は「ない」と同じになるので、いつも 4 バイトは置く
        if glyf.is_empty() {
            glyf = glyf.zeros(4);
        }
        if let Some((_, head)) = self.tables.iter_mut().find(|t| &t.0 == b"head") {
            head[50..52].copy_from_slice(&u16::from(long).to_be_bytes());
        }
        self.table(b"glyf", glyf.0).table(b"loca", loca.0)
    }
}

/// Type 2 の命令の名前と番号（2 バイトの命令は 12 の後ろの番号に 256 を足す）。
const OPERATORS: &[(&str, u16)] = &[
    ("hstem", 1),
    ("vstem", 3),
    ("vmoveto", 4),
    ("rlineto", 5),
    ("hlineto", 6),
    ("vlineto", 7),
    ("rrcurveto", 8),
    ("callsubr", 10),
    ("return", 11),
    ("endchar", 14),
    ("hstemhm", 18),
    ("hintmask", 19),
    ("cntrmask", 20),
    ("rmoveto", 21),
    ("hmoveto", 22),
    ("vstemhm", 23),
    ("rcurveline", 24),
    ("rlinecurve", 25),
    ("vvcurveto", 26),
    ("hhcurveto", 27),
    ("callgsubr", 29),
    ("vhcurveto", 30),
    ("hvcurveto", 31),
    ("dotsection", 256),
    ("and", 256 + 3),
    ("or", 256 + 4),
    ("not", 256 + 5),
    ("abs", 256 + 9),
    ("add", 256 + 10),
    ("sub", 256 + 11),
    ("div", 256 + 12),
    ("neg", 256 + 14),
    ("eq", 256 + 15),
    ("drop", 256 + 18),
    ("put", 256 + 20),
    ("get", 256 + 21),
    ("ifelse", 256 + 22),
    ("random", 256 + 23),
    ("mul", 256 + 24),
    ("sqrt", 256 + 26),
    ("dup", 256 + 27),
    ("exch", 256 + 28),
    ("index", 256 + 29),
    ("roll", 256 + 30),
    ("hflex", 256 + 34),
    ("flex", 256 + 35),
    ("hflex1", 256 + 36),
    ("flex1", 256 + 37),
];

/// Type 2 の命令の並び。空白で区切った、数（`.` があれば 16.16 で書く）・命令の名前・`#` のあとに 16 進の生のバイト
/// （`hintmask #80` のように）。
pub fn charstring(text: &str) -> Vec<u8> {
    let mut b = Be::new();
    for word in text.split_ascii_whitespace() {
        b = if let Some(hex) = word.strip_prefix('#') {
            let digits: Vec<u8> =
                hex.chars().map(|c| u8::try_from(c.to_digit(16).expect("16 進")).expect("1 桁")).collect();
            digits.chunks(2).fold(b, |b, d| b.u8(d[0] << 4 | d[1]))
        } else if let Some(&(_, op)) = OPERATORS.iter().find(|o| o.0 == word) {
            if op < 256 { b.u8(op.to_be_bytes()[1]) } else { b.u8(12).u8(op.to_be_bytes()[1]) }
        } else if word.contains('.') {
            let v: f64 = word.parse().unwrap_or_else(|_| panic!("数でも命令でもない {word}"));
            #[allow(clippy::cast_possible_truncation, reason = "16.16 に入る数だけを書く")]
            b.u8(255).i32((v * 65536.0).round() as i32)
        } else {
            let v: i32 = word.parse().unwrap_or_else(|_| panic!("数でも命令でもない {word}"));
            integer(b, v, false)
        };
    }
    b.0
}

/// 整数（`dict` なら DICT の書き方。形は 1〜3 バイトまで同じ）。
fn integer(b: Be, v: i32, dict: bool) -> Be {
    match v {
        -107..=107 => b.u8(u8::try_from(v + 139).expect("1 バイト")),
        108..=1131 => {
            let v = v - 108;
            b.u8(u8::try_from(247 + (v >> 8)).expect("頭")).u8(u8::try_from(v & 255).expect("後ろ"))
        }
        -1131..=-108 => {
            let v = -v - 108;
            b.u8(u8::try_from(251 + (v >> 8)).expect("頭")).u8(u8::try_from(v & 255).expect("後ろ"))
        }
        -32768..=32767 => b.u8(28).i16(i16::try_from(v).expect("i16")),
        _ if dict => b.u8(29).i32(v),
        _ => panic!("Type 2 の整数は 16 ビットまで：{v}"),
    }
}

/// DICT の位置（いつも 5 バイト。長さが位置で変わらないように）。
fn place(b: Be, v: usize) -> Be {
    b.u8(29).i32(i32::try_from(v).expect("位置"))
}

/// DICT の実数（10 進の文字列から）。
fn real(b: Be, text: &str) -> Be {
    let mut nibbles: Vec<u8> = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        nibbles.push(match c {
            '0'..='9' => u8::try_from(c).expect("ASCII") - b'0',
            '.' => 10,
            'E' if chars.peek() == Some(&'-') => {
                chars.next();
                12
            }
            'E' => 11,
            '-' => 14,
            _ => panic!("実数の字 {c}"),
        });
    }
    nibbles.push(15);
    if nibbles.len() % 2 == 1 {
        nibbles.push(15);
    }
    nibbles.chunks(2).fold(b.u8(30), |b, d| b.u8(d[0] << 4 | d[1]))
}

/// CFF の索引（INDEX）。
pub fn cff_index(items: &[Vec<u8>]) -> Vec<u8> {
    let b = Be::new().u16(u16::try_from(items.len()).expect("数"));
    if items.is_empty() {
        return b.0;
    }
    let total = items.iter().map(Vec::len).sum::<usize>() + 1;
    let size = (1..=4u8).find(|&s| total < 1usize << (8 * u32::from(s))).expect("大きさ");
    let mut b = b.u8(size);
    let mut at = 1usize;
    for item in core::iter::once(&Vec::new()).chain(items) {
        at += item.len();
        let bytes = u32::try_from(at).expect("位置").to_be_bytes();
        b = b.bytes(&bytes[4 - usize::from(size)..]);
    }
    items.iter().fold(b, |b, item| b.bytes(item)).0
}

/// CFF の行列（6 つの実数を 10 進で）。
pub type Matrix = [&'static str; 6];

/// 副手続きと行列の組（CID でない書体は 1 つだけ。CID の書体は FD ごと）。
#[derive(Debug, Clone, Default)]
pub struct CffPart {
    /// FD の行列（CID だけ）
    pub matrix: Option<Matrix>,
    pub subrs: Vec<Vec<u8>>,
}

/// `CFF ` の表。
#[derive(Debug, Clone, Default)]
pub struct Cff {
    pub matrix: Option<Matrix>,
    /// 命令の形（書かなければ 2 とみなされる）
    pub kind: Option<i32>,
    /// `charset` の表（なければ番号 0 ＝ ISOAdobe）
    pub charset: Option<Vec<u8>>,
    /// 書かれた表でなく、決まった `charset` の番号
    pub charset_id: Option<i32>,
    pub globals: Vec<Vec<u8>>,
    pub chars: Vec<Vec<u8>>,
    pub parts: Vec<CffPart>,
    /// FDSelect の表（あれば CID の書体になる）
    pub select: Option<Vec<u8>>,
}

impl Cff {
    /// 副手続きも行列もない、CID でない書体。
    pub fn new(chars: &[&str]) -> Cff {
        Cff { chars: chars.iter().map(|c| charstring(c)).collect(), parts: vec![CffPart::default()], ..Cff::default() }
    }

    pub fn globals(mut self, subrs: &[&str]) -> Cff {
        self.globals = subrs.iter().map(|c| charstring(c)).collect();
        self
    }

    /// `part` 番目の組の副手続き。
    pub fn subrs(mut self, part: usize, subrs: &[&str]) -> Cff {
        self.parts[part].subrs = subrs.iter().map(|c| charstring(c)).collect();
        self
    }

    pub fn build(&self) -> Vec<u8> {
        // 位置はどれも 5 バイトで書くので、1 度目に長さだけを決め、2 度目に正しい位置を入れる
        let mut at = [0usize; 5];
        let mut out = Vec::new();
        for _ in 0..2 {
            (out, at) = self.write(at);
        }
        out
    }

    /// `at` は（charset, FDSelect, CharStrings, FDArray, 1 つ目の Private）の位置。
    fn write(&self, at: [usize; 5]) -> (Vec<u8>, [usize; 5]) {
        let matrix = |b: Be, m: &Option<Matrix>| match m {
            Some(m) => m.iter().fold(b, |b, v| real(b, v)).u8(12).u8(7),
            None => b,
        };
        // Private は、副手続きがあれば Subrs（自分の頭からの位置）だけを持つ
        let privates: Vec<(Vec<u8>, usize)> = self
            .parts
            .iter()
            .map(|p| {
                if p.subrs.is_empty() {
                    return (Vec::new(), 0);
                }
                let dict = place(Be::new(), 6).u8(19);
                assert_eq!(dict.len(), 6, "Private の長さ");
                (dict.bytes(&cff_index(&p.subrs)).0, 6)
            })
            .collect();
        let starts: Vec<usize> = privates
            .iter()
            .scan(at[4], |p, d| {
                let here = *p;
                *p += d.0.len();
                Some(here)
            })
            .collect();
        let private = |b: Be, k: usize| place(place(b, privates[k].1), starts[k]).u8(18);

        let mut top = Be::new();
        if self.select.is_some() {
            // ROS がいちばん初め
            top = integer(integer(integer(top, 391, true), 392, true), 0, true).u8(12).u8(30);
        }
        top = matrix(top, &self.matrix);
        if let Some(kind) = self.kind {
            top = integer(top, kind, true).u8(12).u8(6);
        }
        if self.charset.is_some() {
            top = place(top, at[0]).u8(15);
        } else if let Some(id) = self.charset_id {
            top = integer(top, id, true).u8(15);
        }
        top = place(top, at[2]).u8(17);
        if self.select.is_some() {
            top = place(top, at[1]).u8(12).u8(37);
            top = place(top, at[3]).u8(12).u8(36);
        } else if !self.parts.is_empty() {
            top = private(top, 0);
        }

        let mut b = Be::new()
            .bytes(&[1, 0, 4, 4])
            .bytes(&cff_index(&[b"Test".to_vec()]))
            .bytes(&cff_index(&[top.0]))
            .bytes(&cff_index(&[b"Adobe".to_vec(), b"Identity".to_vec()]))
            .bytes(&cff_index(&self.globals));
        let mut now = [0usize; 5];
        now[0] = b.len();
        b = b.bytes(self.charset.as_deref().unwrap_or(&[]));
        now[1] = b.len();
        b = b.bytes(self.select.as_deref().unwrap_or(&[]));
        now[2] = b.len();
        b = b.bytes(&cff_index(&self.chars));
        now[3] = b.len();
        if self.select.is_some() {
            let dicts: Vec<Vec<u8>> =
                self.parts.iter().enumerate().map(|(k, p)| private(matrix(Be::new(), &p.matrix), k).0).collect();
            b = b.bytes(&cff_index(&dicts));
        }
        now[4] = b.len();
        for p in &privates {
            b = b.bytes(&p.0);
        }
        (b.0, now)
    }
}

impl FontBuilder {
    /// CFF の輪郭の書体にする。
    pub fn with_cff(self, cff: &Cff) -> FontBuilder {
        self.version(b"OTTO").table(b"CFF ", cff.build())
    }
}
