//! 字形の輪郭を、仕様から本体と別に書いた読み（M5 の単位 G）。`tests/mutate_outline.rs` とファズの対象 `font_glyf`・`font_cff` が、
//! 本体の輪郭と照らす相手。
//!
//! 本体の読みの口を使わず、ファイルの頭からの位置だけで読む。複合の字形も副手続きも再帰で書く（本体は積み上げ）。遅くてよい。
//! 版に入る決め（上限・壊れ扱い・行列の読み替え・横のずらし）は本体と同じものを、ここにもう 1 度書く。

/// 輪郭の命令と座標（`sumie` の幾何と同じ番号：移動 0・線 1・2 次 2・3 次 3・閉じる 5）。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Path {
    pub verbs: Vec<u8>,
    pub coords: Vec<f64>,
}

impl Path {
    fn put(&mut self, verb: u8, points: &[(f64, f64)]) {
        self.verbs.push(verb);
        self.coords.extend(points.iter().flat_map(|p| [p.0, p.1]));
    }
}

/// 輪郭を、書体の単位（× upem）の文字列にする：`M x y`・`L x y`・`Q x y x y`・`C …`・`Z` を空白でつなぐ。1 em の座標は 1 度割った
/// だけなので、掛け戻して 10⁻⁶ で丸めれば元の数になる。
pub fn text(verbs: &[u8], coords: &[f64], upem: u16) -> String {
    let mut at = 0;
    let mut out = Vec::new();
    for &v in verbs {
        let (name, n) = match v {
            0 => ("M", 2),
            1 => ("L", 2),
            2 => ("Q", 4),
            3 => ("C", 6),
            _ => ("Z", 0),
        };
        out.push(name.to_string());
        // 足す 0 は、−0 を 0 にする
        out.extend(coords[at..at + n].iter().map(|c| ((c * f64::from(upem) * 1e6).round() / 1e6 + 0.0).to_string()));
        at += n;
    }
    out.join(" ")
}

/// 読んだ答え。
#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    Outline(Path),
    /// 壊れている
    Broken,
    /// 字形ごとの上限を超えた
    TooMuch,
    /// 仕様の決めがない入力で、読み方が 1 つに決まらない（照らさない）
    Unknown,
    /// 輪郭の表がない（頭が壊れた `CFF ` も）
    NoTable,
}

const MAX_POINTS: usize = 65_536;
const MAX_NESTING: usize = 16;
const MAX_PARTS: usize = 1024;
const MAX_STEPS: usize = 65_536;
const MAX_STACK: usize = 48;
const MAX_CALLS: usize = 10;

/// 読めなかった理由。
enum No {
    Broken,
    TooMuch,
    Unknown,
}
type Read<T> = Result<T, No>;
use No::{Broken, TooMuch};

/// 書体 1 つ：ファイルと、書体の頭の位置。
#[derive(Clone, Copy)]
pub(super) struct Font<'a> {
    file: &'a [u8],
    base: usize,
}

/// 読んでよい範囲（ファイルの頭からの位置）。
#[derive(Clone, Copy)]
pub(super) struct Span {
    pub(super) lo: usize,
    pub(super) hi: usize,
}

impl<'a> Font<'a> {
    /// ファイルの `face` 番目の書体。
    pub(super) fn open(file: &'a [u8], face: u32) -> Option<Font<'a>> {
        let mut font = Font { file, base: 0 };
        if file.get(..4) == Some(b"ttcf") {
            font.base = font.num(Span { lo: 0, hi: file.len() }, 12 + 4 * face as usize, 4)?;
        }
        Some(font)
    }

    pub(super) fn num(&self, s: Span, at: usize, n: usize) -> Option<usize> {
        let from = s.lo.checked_add(at)?;
        let bytes = self.file.get(from..from.checked_add(n)?).filter(|_| from + n <= s.hi)?;
        Some(bytes.iter().fold(0, |v, &b| v * 256 + usize::from(b)))
    }

    /// 2 の補数の 2 バイト。
    pub(super) fn int(&self, s: Span, at: usize) -> Option<i64> {
        self.num(s, at, 2).map(|v| signed(v, 16))
    }

    pub(super) fn table(&self, tag: &[u8; 4]) -> Option<Span> {
        let all = Span { lo: 0, hi: self.file.len() };
        let rows = self.num(all, self.base + 4, 2)?.min(256);
        for i in 0..rows {
            let row = self.base + 12 + 16 * i;
            let (at, len) = (self.num(all, row + 8, 4)?, self.num(all, row + 12, 4)?);
            if self.file.get(row..row + 4) == Some(&tag[..]) && len > 0 {
                return (at < self.file.len()).then(|| Span { lo: at, hi: (at + len).min(self.file.len()) });
            }
        }
        None
    }
}

pub(super) fn signed(v: usize, bits: u32) -> i64 {
    let v = i64::try_from(v).expect("32 ビットまで");
    if v >> (bits - 1) == 1 { v - (1 << bits) } else { v }
}

/// 可変の差分：字形の番号・点（単純な字形は輪郭の点、複合の字形は部品の位置。どちらも後ろに仮の点 4 つ）・輪郭ごとの点の数から、
/// 点ごとの動き。上限を超えたら `None`。
pub type Moves<'m> = dyn FnMut(usize, &[(f64, f64)], &[usize]) -> Option<Vec<(f64, f64)>> + 'm;

/// ファイル `file` の `face` 番目の書体の、字形 `glyph` の輪郭（1 em の座標）。
pub fn outline(file: &[u8], face: u32, glyph: u16) -> Answer {
    varied(file, face, glyph, &mut |_, points, _| Some(vec![(0.0, 0.0); points.len()]))
}

/// [`outline`] に、可変の差分を足したもの（`glyf` だけ）。
pub fn varied(file: &[u8], face: u32, glyph: u16, moves: &mut Moves<'_>) -> Answer {
    let Some(font) = Font::open(file, face) else { return Answer::NoTable };
    let head = |tag: &[u8; 4], at: usize| font.table(tag).and_then(|t| font.num(t, at, 2));
    let (Some(upem), Some(glyphs)) = (head(b"head", 18), head(b"maxp", 4)) else { return Answer::NoTable };
    let glyph = usize::from(glyph);
    let answer = match (font.table(b"glyf"), font.table(b"loca"), font.table(b"CFF ")) {
        (Some(glyf), Some(loca), _) => {
            let long = head(b"head", 50) != Some(0);
            TrueType { font, glyf, loca, long, glyphs, points: 0, parts: 0, contours: 0, moves }
                .path(glyph, upem as f64)
        }
        (_, _, Some(cff)) => match Compact::open(font, cff) {
            Ok(mut c) => c.path(glyph, upem as f64),
            Err(_) => return Answer::NoTable,
        },
        _ => return Answer::NoTable,
    };
    match answer {
        Ok(path) => Answer::Outline(path),
        Err(Broken) => Answer::Broken,
        Err(TooMuch) => Answer::TooMuch,
        Err(No::Unknown) => Answer::Unknown,
    }
}

// ---- glyf ----

type Dot = (f64, f64, bool);

struct TrueType<'a, 'm, 'f> {
    font: Font<'a>,
    glyf: Span,
    loca: Span,
    long: bool,
    glyphs: usize,
    /// ここまでに読んだ点と部品の数
    points: usize,
    parts: usize,
    contours: usize,
    moves: &'m mut Moves<'f>,
}

impl TrueType<'_, '_, '_> {
    fn path(&mut self, g: usize, upem: f64) -> Read<Path> {
        let mut out = Path::default();
        for c in self.glyph(g, 0)? {
            curve(&c, upem, &mut out);
        }
        Ok(out)
    }

    /// 横のずらし：左の余白 − xMin（`hmtx` に余白がなければずらさない）。
    fn shift(&self, g: usize, x_min: i64) -> f64 {
        let longs = self.font.table(b"hhea").and_then(|t| self.font.num(t, 34, 2)).unwrap_or(0).min(self.glyphs);
        let at = if g < longs { 4 * g + 2 } else { 4 * longs + 2 * (g - longs) };
        let bearing = self.font.table(b"hmtx").and_then(|t| self.font.int(t, at));
        bearing.map_or(0.0, |b| (b - x_min) as f64)
    }

    /// 輪郭の並び（書体の単位）。`outer` は外の複合の字形の数。
    fn glyph(&mut self, g: usize, outer: usize) -> Read<Vec<Vec<Dot>>> {
        if g >= self.glyphs {
            return Err(Broken);
        }
        let at = |k: usize| {
            if self.long {
                self.font.num(self.loca, 4 * k, 4)
            } else {
                self.font.num(self.loca, 2 * k, 2).map(|v| 2 * v)
            }
        };
        let size = self.glyf.hi - self.glyf.lo;
        let (lo, hi) = (at(g).ok_or(Broken)?, at(g + 1).unwrap_or(size));
        if lo == hi {
            (self.moves)(g, &[(0.0, 0.0); 4], &[]).ok_or(TooMuch)?;
            return Ok(Vec::new());
        }
        if lo > hi || lo >= size {
            return Err(Broken);
        }
        let d = Span { lo: self.glyf.lo + lo, hi: self.glyf.lo + hi.min(size) };
        match self.font.int(d, 0).ok_or(Broken)? {
            0 => {
                (self.moves)(g, &[(0.0, 0.0); 4], &[]).ok_or(TooMuch)?;
                Ok(Vec::new())
            }
            n if n > 0 => {
                let mut c = self.simple(d, usize::try_from(n).expect("正"))?;
                let mut points: Vec<(f64, f64)> = c.iter().flatten().map(|p| (p.0, p.1)).collect();
                points.extend([(0.0, 0.0); 4]);
                let counts: Vec<usize> = c.iter().map(Vec::len).collect();
                let moves = (self.moves)(g, &points, &counts).ok_or(TooMuch)?;
                // 動いたあとの原点が 0 に来るようにずらす
                let shift = self.shift(g, self.font.int(d, 2).ok_or(Broken)?) - moves[moves.len() - 4].0;
                for (p, m) in c.iter_mut().flatten().zip(&moves) {
                    (p.0, p.1) = (p.0 + m.0 + shift, p.1 + m.1);
                }
                Ok(c)
            }
            _ => self.compound(g, d, outer + 1),
        }
    }

    fn simple(&mut self, d: Span, contours: usize) -> Read<Vec<Vec<Dot>>> {
        let f = self.font;
        let num = |at: usize, n: usize| f.num(d, at, n).ok_or(Broken);
        self.contours += contours;
        if self.contours > MAX_POINTS {
            return Err(TooMuch);
        }
        let ends = (0..contours).map(|k| num(10 + 2 * k, 2).map(|e| e + 1)).collect::<Read<Vec<_>>>()?;
        if ends.windows(2).any(|w| w[0] > w[1]) {
            return Err(Broken);
        }
        let n = *ends.last().expect("1 本以上");
        self.points += n;
        if self.points > MAX_POINTS {
            return Err(TooMuch);
        }
        let mut at = 10 + 2 * contours;
        at += 2 + num(at, 2)?;
        let mut flags = Vec::new();
        while flags.len() < n {
            let flag = num(at, 1)?;
            at += 1;
            flags.push(flag);
            if flag & 8 != 0 {
                let more = num(at, 1)?;
                at += 1;
                flags.extend(std::iter::repeat_n(flag, more));
            }
        }
        flags.truncate(n);
        // 差を並べてから、足し上げる
        let mut axis = |short: usize, same: usize| -> Read<Vec<i64>> {
            let mut out = Vec::new();
            let mut now = 0;
            for flag in &flags {
                if flag & short != 0 {
                    let v = i64::try_from(num(at, 1)?).expect("1 バイト");
                    at += 1;
                    now += if flag & same != 0 { v } else { -v };
                } else if flag & same == 0 {
                    now += signed(num(at, 2)?, 16);
                    at += 2;
                }
                out.push(now);
            }
            Ok(out)
        };
        let (xs, ys) = (axis(2, 16)?, axis(4, 32)?);
        let dots: Vec<Dot> = (0..n).map(|k| (xs[k] as f64, ys[k] as f64, flags[k] & 1 != 0)).collect();
        let starts = std::iter::once(0).chain(ends.iter().copied());
        Ok(starts.zip(&ends).map(|(a, &b)| dots[a..b].to_vec()).collect())
    }

    fn compound(&mut self, g: usize, d: Span, depth: usize) -> Read<Vec<Vec<Dot>>> {
        let f = self.font;
        let num = |at: usize, n: usize| f.num(d, at, n).ok_or(Broken);
        let int = |at: usize| num(at, 2).map(|v| signed(v, 16));
        let two14 = |at: usize| int(at).map(|v| v as f64 / 16384.0);
        // 部品を全部読んでから組む
        let mut parts = Vec::new();
        let mut at = 10;
        loop {
            self.parts += 1;
            if self.parts > MAX_PARTS {
                return Err(TooMuch);
            }
            let (flags, glyph) = (num(at, 2)?, num(at + 2, 2)?);
            at += 4;
            let words = flags & 1 != 0;
            let size = if words { 2 } else { 1 };
            let args = (num(at, size)?, num(at + size, size)?);
            at += 2 * size;
            let (m, used) = if flags & 0x08 != 0 {
                ([two14(at)?, 0.0, 0.0, two14(at)?], 2)
            } else if flags & 0x40 != 0 {
                ([two14(at)?, 0.0, 0.0, two14(at + 2)?], 4)
            } else if flags & 0x80 != 0 {
                ([two14(at)?, two14(at + 2)?, two14(at + 4)?, two14(at + 6)?], 8)
            } else {
                ([1.0, 0.0, 0.0, 1.0], 0)
            };
            at += used;
            parts.push((flags, glyph, args, m, if words { 16 } else { 8 }));
            if flags & 0x20 == 0 {
                break;
            }
        }
        let mut points = vec![(0.0, 0.0); parts.len() + 4];
        for (p, (flags, _, args, _, bits)) in points.iter_mut().zip(&parts) {
            if flags & 2 != 0 {
                *p = (signed(args.0, *bits) as f64, signed(args.1, *bits) as f64);
            }
        }
        let moves = (self.moves)(g, &points, &[]).ok_or(TooMuch)?;
        if depth > MAX_NESTING {
            return Err(TooMuch);
        }
        // 原点の動いた分だけ、部品を逆へずらす（点どうしで合わせる部品は、合わせる相手がもうずれている）
        let drift = moves[parts.len()].0;
        let mut all: Vec<Vec<Dot>> = Vec::new();
        for (k, (flags, glyph, args, m, _)) in parts.into_iter().enumerate() {
            let child = self.glyph(glyph, depth)?;
            let turn = |x: f64, y: f64| (m[0] * x + m[2] * y, m[1] * x + m[3] * y);
            let (dx, dy) = if flags & 2 != 0 {
                let (dx, dy) = (points[k].0 + moves[k].0, points[k].1 + moves[k].1);
                let (dx, dy) = if flags & 0x1800 == 0x0800 { turn(dx, dy) } else { (dx, dy) };
                (dx - drift, dy)
            } else {
                let there = *all.iter().flatten().nth(args.0).ok_or(Broken)?;
                let here = *child.iter().flatten().nth(args.1).ok_or(Broken)?;
                let here = turn(here.0, here.1);
                (there.0 - here.0, there.1 - here.1)
            };
            all.extend(child.into_iter().map(|c| {
                c.into_iter()
                    .map(|(x, y, on)| {
                        let (x, y) = turn(x, y);
                        (x + dx, y + dy, on)
                    })
                    .collect::<Vec<Dot>>()
            }));
        }
        Ok(all)
    }
}

/// 1 本の輪郭：曲線の外の点が続く所に真ん中の点を足し、曲線の上の点から始まるように回してから書く。
fn curve(c: &[Dot], upem: f64, out: &mut Path) {
    if c.len() < 2 {
        return;
    }
    let mid = |a: Dot, b: Dot| ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0, true);
    let last = c[c.len() - 1];
    let mut ring: Vec<Dot> = c.to_vec();
    if !c[0].2 {
        if last.2 {
            ring.rotate_right(1);
        } else {
            ring.insert(0, mid(c[0], last));
        }
    }
    let mut full = vec![ring[0]];
    for w in ring.windows(2) {
        if !w[0].2 && !w[1].2 {
            full.push(mid(w[0], w[1]));
        }
        full.push(w[1]);
    }
    if !full[full.len() - 1].2 {
        full.push(ring[0]);
    }
    let em = |p: Dot| (p.0 / upem, p.1 / upem);
    out.put(0, &[em(full[0])]);
    let mut k = 1;
    while k < full.len() {
        if full[k].2 {
            out.put(1, &[em(full[k])]);
            k += 1;
        } else {
            out.put(2, &[em(full[k]), em(full[k + 1])]);
            k += 2;
        }
    }
    out.put(5, &[]);
}

// ---- CFF ----

type Dict = Vec<(usize, Vec<f64>)>;

struct Compact<'a> {
    font: Font<'a>,
    table: Span,
    /// どれも表の頭からの位置
    globals: usize,
    chars: usize,
    top: Dict,
    /// CID でない書体の副手続きの並び
    locals: usize,
    steps: usize,
}

impl<'a> Compact<'a> {
    /// 並びの頭：（数, 位置のバイト数）。
    fn index(&self, at: usize) -> Read<(usize, usize)> {
        let count = self.font.num(self.table, at, 2).ok_or(Broken)?;
        let size = if count == 0 { 1 } else { self.font.num(self.table, at + 2, 1).ok_or(Broken)? };
        if (1..=4).contains(&size) { Ok((count, size)) } else { Err(Broken) }
    }

    /// 並びの `i` 番目の位置（表の頭から）。
    fn mark(&self, at: usize, i: usize) -> Read<usize> {
        let (count, size) = self.index(at)?;
        let v = self.font.num(self.table, at + 3 + i * size, size).filter(|&v| v > 0).ok_or(Broken)?;
        Ok(at + 2 + (count + 1) * size + v)
    }

    fn after(&self, at: usize) -> Read<usize> {
        let (count, _) = self.index(at)?;
        if count == 0 { Ok(at + 2) } else { self.mark(at, count) }
    }

    /// `i` 番目の項目の範囲（表の頭から）。
    fn item(&self, at: usize, i: usize) -> Read<Span> {
        if i >= self.index(at)?.0 {
            return Err(Broken);
        }
        let (lo, hi) = (self.mark(at, i)?, self.mark(at, i + 1)?);
        if lo <= hi && hi <= self.table.hi - self.table.lo { Ok(Span { lo, hi }) } else { Err(Broken) }
    }

    fn bytes(&self, s: Span) -> &'a [u8] {
        &self.font.file[self.table.lo + s.lo..self.table.lo + s.hi]
    }

    fn step(&mut self) -> Read<()> {
        self.steps += 1;
        if self.steps > MAX_STEPS { Err(TooMuch) } else { Ok(()) }
    }

    fn open(font: Font<'a>, table: Span) -> Read<Compact<'a>> {
        let mut c = Compact { font, table, globals: 0, chars: 0, top: Vec::new(), locals: 0, steps: 0 };
        let (major, size) = (font.num(table, 0, 1), font.num(table, 2, 1).ok_or(Broken)?);
        if major != Some(1) {
            return Err(Broken);
        }
        let tops = c.after(size)?;
        let strings = c.after(tops)?;
        c.globals = c.after(strings)?;
        c.index(c.globals)?;
        c.top = c.dict(c.item(tops, 0)?)?;
        c.chars = place(&c.top, 17);
        if c.chars == 0 || last(&c.top, 256 + 6).is_some_and(|k| k.last() != Some(&2.0) && !k.is_empty()) {
            return Err(Broken);
        }
        c.index(c.chars)?;
        if last(&c.top, 256 + 30).is_some() {
            let (array, select) = (place(&c.top, 256 + 36), place(&c.top, 256 + 37));
            if array == 0 || select == 0 || select > table.hi - table.lo {
                return Err(Broken);
            }
            c.index(array)?;
        } else {
            let top = c.top.clone();
            c.locals = c.locals(&top)?;
        }
        Ok(c)
    }

    fn dict(&mut self, s: Span) -> Read<Dict> {
        let d = self.bytes(s);
        let mut out = Vec::new();
        // 実数は字のまま持ち、使うものだけを終わりに数にする
        let mut args: Vec<Result<i64, String>> = Vec::new();
        let mut k = 0;
        let byte = |k: usize| d.get(k).copied().map(usize::from).ok_or(Broken);
        while k < d.len() {
            self.step()?;
            let b = byte(k)?;
            k += 1;
            let v = match b {
                0..=21 => {
                    let op = if b == 12 { 256 + byte(k)? } else { b };
                    k += usize::from(b == 12);
                    out.push((op, std::mem::take(&mut args)));
                    continue;
                }
                28 => {
                    k += 2;
                    Ok(signed(byte(k - 2)? << 8 | byte(k - 1)?, 16))
                }
                29 => {
                    k += 4;
                    Ok(signed((0..4).try_fold(0, |v, i| Ok(v << 8 | byte(k - 4 + i)?))?, 32))
                }
                30 => {
                    let mut text = String::new();
                    let mut halves = 0;
                    'read: loop {
                        let b = byte(k)?;
                        k += 1;
                        for half in [b / 16, b % 16] {
                            text += match half {
                                0..=9 => ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"][half],
                                10 => ".",
                                11 => "E",
                                12 => "E-",
                                14 => "-",
                                15 => break 'read,
                                _ => "?",
                            };
                            halves += 1;
                            if halves > 64 {
                                return Err(Broken);
                            }
                        }
                    }
                    Err(text)
                }
                32..=254 => Ok(short(b, || {
                    k += 1;
                    byte(k - 1)
                })?),
                _ => return Err(Broken),
            };
            args.push(v);
            if args.len() > MAX_STACK {
                return Err(Broken);
            }
        }
        // 使う命令ごとの、いちばん後のものだけ：（命令, 使う引数の数）
        let used = [
            (15, 1),
            (17, 1),
            (18, 2),
            (19, 1),
            (256 + 6, 1),
            (256 + 7, 6),
            (256 + 30, 0),
            (256 + 36, 1),
            (256 + 37, 1),
        ];
        let mut kept = Vec::new();
        for (op, n) in used {
            let Some((_, args)) = out.iter().rev().find(|e: &&(usize, Vec<Result<i64, String>>)| e.0 == op) else {
                continue;
            };
            // 行列は、ちょうど 6 つのときだけ
            let args = if args.len() < n || (n == 6 && args.len() != 6) { &[] } else { &args[args.len() - n..] };
            let number = |v: &Result<i64, String>| match v {
                Ok(v) => Ok(*v as f64),
                Err(text) => text.parse().ok().filter(|v: &f64| v.is_finite()).ok_or(Broken),
            };
            kept.push((op, args.iter().map(number).collect::<Read<Vec<f64>>>()?));
        }
        Ok(kept)
    }

    /// 副手続きの並びの位置（なければ 0）。
    fn locals(&mut self, dict: &Dict) -> Read<usize> {
        let Some([.., size, at]) = last(dict, 18).map(Vec::as_slice) else { return Ok(0) };
        let (size, at) = (whole(*size), whole(*at));
        if at + size > self.table.hi - self.table.lo {
            return Err(Broken);
        }
        let private = self.dict(Span { lo: at, hi: at + size })?;
        let subrs = place(&private, 19);
        if subrs == 0 {
            return Ok(0);
        }
        self.index(at + subrs)?;
        Ok(at + subrs)
    }

    fn path(&mut self, g: usize, upem: f64) -> Read<Path> {
        self.steps = 0;
        let code = self.item(self.chars, g)?;
        let cid = last(&self.top, 256 + 30).is_some();
        let (dict, locals) = if cid {
            let no = self.fd(g)?;
            let dict = self.dict(self.item(place(&self.top, 256 + 36), no)?)?;
            let locals = self.locals(&dict)?;
            (dict, locals)
        } else {
            (Vec::new(), self.locals)
        };
        let of = |d: &Dict| last(d, 256 + 7).and_then(|m| <[f64; 6]>::try_from(m.as_slice()).ok());
        let matrix = em_matrix(of(&self.top), of(&dict), upem);
        let mut out = Vec::new();
        let mut run = Run::new(locals);
        self.play(&mut run, code, 0, &mut out)?;
        if let Some([x, y, base, accent]) = run.accent {
            if cid {
                return Err(Broken);
            }
            for (code, x, y) in [(base, 0, 0), (accent, x, y)] {
                let g = self.standard(code >> 16)?;
                let mut inner = Run::new(locals);
                (inner.x, inner.y) = (x, y);
                self.play(&mut inner, self.item(self.chars, g)?, 0, &mut out)?;
                if inner.accent.is_some() {
                    return Err(Broken);
                }
            }
        }
        let em = |&(x, y): &(i64, i64)| match matrix {
            None => (x as f64 / (upem * 65536.0), y as f64 / (upem * 65536.0)),
            Some([a, b, c, d, e, f]) => {
                let (x, y) = (x as f64 / 65536.0, y as f64 / 65536.0);
                (a * x + c * y + e, b * x + d * y + f)
            }
        };
        let mut path = Path::default();
        for contour in out.iter().filter(|c| c.len() > 1) {
            for (k, piece) in contour.iter().enumerate() {
                let points: Vec<_> = piece.iter().map(em).collect();
                path.put(
                    if k == 0 {
                        0
                    } else if points.len() == 1 {
                        1
                    } else {
                        3
                    },
                    &points,
                );
            }
            path.put(5, &[]);
        }
        Ok(path)
    }

    fn fd(&self, g: usize) -> Read<usize> {
        let at = place(&self.top, 256 + 37);
        let num = |k: usize, n: usize| self.font.num(self.table, at + k, n);
        match num(0, 1) {
            Some(0) => num(1 + g, 1).ok_or(Broken),
            Some(3) => {
                let count = num(1, 2).ok_or(Broken)?;
                let firsts: Vec<Option<usize>> = (0..=count).map(|k| num(3 + 3 * k, 2)).collect();
                // 増える順でない・途中で切れた並びは、読み方が決まらない
                if firsts.iter().any(Option::is_none) || firsts.windows(2).any(|w| w[0] >= w[1]) {
                    return Err(No::Unknown);
                }
                let row = (0..count).find(|&k| firsts[k] <= Some(g) && Some(g) < firsts[k + 1]).ok_or(Broken)?;
                num(5 + 3 * row, 1).ok_or(Broken)
            }
            _ => Err(Broken),
        }
    }

    /// StandardEncoding の字の字形の番号。
    fn standard(&self, code: i64) -> Read<usize> {
        let sid = usize::try_from(code).ok().and_then(|c| STANDARD.get(c)).copied().unwrap_or(0);
        if sid == 0 {
            return Err(Broken);
        }
        let at = match place(&self.top, 15) {
            0 => return Ok(sid),
            1 | 2 => return Err(Broken),
            at => at,
        };
        let num = |k: usize, n: usize| self.font.num(self.table, at + k, n).ok_or(Broken);
        let form = num(0, 1)?;
        let count = self.index(self.chars)?.0;
        let (mut k, mut g) = (1, 1);
        while g < count {
            let first = num(k, 2)?;
            k += 2;
            let more = match form {
                0 => 0,
                1 | 2 => num(k, form)?,
                _ => return Err(Broken),
            };
            k += if form == 0 { 0 } else { form };
            if (first..=first + more).contains(&sid) {
                return Ok(g + sid - first);
            }
            g += more + 1;
        }
        Err(Broken)
    }

    /// 命令の並びを、終わりまで動かす。`Ok(true)` は endchar で全体が終わったこと。
    fn play(&mut self, r: &mut Run, code: Span, depth: usize, out: &mut Vec<Vec<Vec<(i64, i64)>>>) -> Read<bool> {
        let d = self.bytes(code);
        let mut k = 0;
        let byte = |k: usize| d.get(k).copied().map(usize::from).ok_or(Broken);
        while k < d.len() {
            self.step()?;
            let b = byte(k)?;
            k += 1;
            let number = match b {
                28 => {
                    k += 2;
                    Some(signed(byte(k - 2)? << 8 | byte(k - 1)?, 16) << 16)
                }
                255 => {
                    k += 4;
                    Some(signed((0..4).try_fold(0, |v, i| Ok(v << 8 | byte(k - 4 + i)?))?, 32))
                }
                32..=254 => {
                    let v = short(b, || {
                        k += 1;
                        byte(k - 1)
                    })?;
                    Some(v << 16)
                }
                _ => None,
            };
            if let Some(v) = number {
                r.push(v)?;
                continue;
            }
            match b {
                10 | 29 => {
                    let at = if b == 10 { r.locals } else { self.globals };
                    let no = r.pop()? >> 16;
                    if at == 0 {
                        return Err(Broken);
                    }
                    let count = self.index(at)?.0;
                    let bias = if count < 1240 {
                        107
                    } else if count < 33900 {
                        1131
                    } else {
                        32768
                    };
                    let inner = self.item(at, usize::try_from(no + bias).map_err(|_| Broken)?)?;
                    if depth == MAX_CALLS {
                        return Err(TooMuch);
                    }
                    if self.play(r, inner, depth + 1, out)? {
                        return Ok(true);
                    }
                }
                11 => return Ok(depth == 0),
                14 => {
                    let extra = usize::from(!r.begun);
                    match r.stack.len() {
                        0 => {}
                        1 if extra == 1 => {}
                        n if n == 4 || n == 4 + extra => {
                            let v = &r.stack[n - 4..];
                            if v[2..].iter().any(|v| !(0..256).contains(&(v >> 16))) {
                                return Err(Broken);
                            }
                            r.accent = Some([v[0], v[1], v[2], v[3]]);
                        }
                        _ => return Err(Broken),
                    }
                    return Ok(true);
                }
                12 => {
                    let op = byte(k)?;
                    k += 1;
                    r.math(op, out)?;
                }
                19 | 20 => {
                    r.stems += r.stack.len() / 2;
                    k += r.stems.div_ceil(8);
                    if k > d.len() {
                        return Err(Broken);
                    }
                    r.done();
                }
                1 | 3 | 18 | 23 => {
                    r.stems += r.stack.len() / 2;
                    r.done();
                }
                _ => {
                    let args = r.stack.clone();
                    r.draw(b, &args, out)?;
                    r.done();
                }
            }
        }
        Ok(false)
    }
}

/// 1〜2 バイトの整数。
fn short(b: usize, mut next: impl FnMut() -> Read<usize>) -> Read<i64> {
    let v = match b {
        32..=246 => return Ok(b as i64 - 139),
        247..=250 => (b as i64 - 247) * 256 + next()? as i64 + 108,
        _ => -((b as i64 - 251) * 256 + next()? as i64 + 108),
    };
    Ok(v)
}

fn last(d: &Dict, op: usize) -> Option<&Vec<f64>> {
    d.iter().rev().find(|e| e.0 == op).map(|e| &e.1)
}

/// 位置か長さ（負・端数・大きすぎるなら 0）。
fn whole(v: f64) -> usize {
    if v >= 0.0 && v.trunc() == v && v <= 2_147_483_647.0 { v as usize } else { 0 }
}

fn place(d: &Dict, op: usize) -> usize {
    last(d, op).and_then(|v| v.last()).map_or(0, |&v| whole(v))
}

/// 1/upem と読む行列なら `None`。
fn em_matrix(top: Option<[f64; 6]>, part: Option<[f64; 6]>, upem: f64) -> Option<[f64; 6]> {
    // 既定とちょうど同じものは、1/upem と書いてあるのと同じ。両方がそうなら、1 度だけ掛ける
    let default = Some([0.001, 0.0, 0.0, 0.001, 0.0, 0.0]);
    if top == default && part == default {
        return None;
    }
    let of = |m| if Some(m) == default { [1.0 / upem, 0.0, 0.0, 1.0 / upem, 0.0, 0.0] } else { m };
    let m = match (top.map(of), part.map(of)) {
        (None, m) | (m, None) => m?,
        // 先に part、あとに top
        (Some(t), Some(p)) => [
            t[0] * p[0] + t[2] * p[1],
            t[1] * p[0] + t[3] * p[1],
            t[0] * p[2] + t[2] * p[3],
            t[1] * p[2] + t[3] * p[3],
            t[0] * p[4] + t[2] * p[5] + t[4],
            t[1] * p[4] + t[3] * p[5] + t[5],
        ],
    };
    let near = |v: f64| (v * upem - 1.0).abs() <= 1.0 / 1024.0;
    let straight = [m[1], m[2], m[4], m[5]] == [0.0; 4];
    if straight && near(m[0]) && near(m[3]) {
        return None;
    }
    let size = m[..4].iter().map(|v| (v * upem).abs()).fold(0.0, f64::max);
    let sane = m.iter().all(|v| v.is_finite())
        && m[0] * m[3] - m[1] * m[2] != 0.0
        && (1.0 / 256.0..=256.0).contains(&size)
        && m[4].abs() <= 256.0
        && m[5].abs() <= 256.0;
    sane.then_some(m)
}

/// 命令の並びを動かす状態。
struct Run {
    locals: usize,
    stack: Vec<i64>,
    store: [i64; 32],
    stems: usize,
    begun: bool,
    x: i64,
    y: i64,
    /// 次に描く線が、新しい輪郭を始めるか
    fresh: bool,
    accent: Option<[i64; 4]>,
}

impl Run {
    fn new(locals: usize) -> Run {
        Run { locals, stack: Vec::new(), store: [0; 32], stems: 0, begun: false, x: 0, y: 0, fresh: true, accent: None }
    }

    fn push(&mut self, v: i64) -> Read<()> {
        self.stack.push(v.clamp(i32::MIN.into(), i32::MAX.into()));
        if self.stack.len() > MAX_STACK { Err(TooMuch) } else { Ok(()) }
    }

    fn pop(&mut self) -> Read<i64> {
        self.stack.pop().ok_or(Broken)
    }

    fn done(&mut self) {
        self.stack.clear();
        self.begun = true;
    }

    /// 差の並び（線なら 1 つ、曲線なら 3 つ）を描く。
    fn piece(&mut self, moves: &[(i64, i64)], out: &mut Vec<Vec<Vec<(i64, i64)>>>) {
        if self.fresh {
            out.push(vec![vec![(self.x, self.y)]]);
            self.fresh = false;
        }
        let points = moves
            .iter()
            .map(|(dx, dy)| {
                self.x += dx;
                self.y += dy;
                (self.x, self.y)
            })
            .collect();
        out.last_mut().expect("始めた").push(points);
    }

    fn draw(&mut self, op: usize, v: &[i64], out: &mut Vec<Vec<Vec<(i64, i64)>>>) -> Read<()> {
        let n = v.len();
        let six = |v: &[i64]| [(v[0], v[1]), (v[2], v[3]), (v[4], v[5])];
        let ok = |t: bool| if t { Ok(()) } else { Err(Broken) };
        match op {
            4 | 21 | 22 => {
                let want = if op == 21 { 2 } else { 1 };
                ok(n == want || (n == want + 1 && !self.begun))?;
                let v = &v[n - want..];
                let (dx, dy) = match op {
                    21 => (v[0], v[1]),
                    22 => (v[0], 0),
                    _ => (0, v[0]),
                };
                self.x += dx;
                self.y += dy;
                self.fresh = true;
            }
            5 => {
                ok(n >= 2 && n.is_multiple_of(2))?;
                v.chunks(2).for_each(|c| self.piece(&[(c[0], c[1])], out));
            }
            6 | 7 => {
                ok(n >= 1)?;
                for (k, &d) in v.iter().enumerate() {
                    self.piece(&[if (k % 2 == 0) == (op == 6) { (d, 0) } else { (0, d) }], out);
                }
            }
            8 => {
                ok(n >= 6 && n.is_multiple_of(6))?;
                v.chunks(6).for_each(|c| self.piece(&six(c), out));
            }
            24 => {
                ok(n >= 8 && n % 6 == 2)?;
                v[..n - 2].chunks(6).for_each(|c| self.piece(&six(c), out));
                self.piece(&[(v[n - 2], v[n - 1])], out);
            }
            25 => {
                ok(n >= 8 && n.is_multiple_of(2))?;
                v[..n - 6].chunks(2).for_each(|c| self.piece(&[(c[0], c[1])], out));
                self.piece(&six(&v[n - 6..]), out);
            }
            26 | 27 => {
                ok(n >= 4 && n % 4 <= 1)?;
                let mut side = if n % 4 == 1 { v[0] } else { 0 };
                for c in v[n % 4..].chunks(4) {
                    let mid = (c[1], c[2]);
                    let ends = if op == 26 { ((side, c[0]), (0, c[3])) } else { ((c[0], side), (c[3], 0)) };
                    self.piece(&[ends.0, mid, ends.1], out);
                    side = 0;
                }
            }
            30 | 31 => {
                ok(n >= 4 && n % 4 <= 1)?;
                let count = n / 4;
                for k in 0..count {
                    let c = &v[4 * k..];
                    let side = if k + 1 == count && n % 4 == 1 { v[n - 1] } else { 0 };
                    let across = (op == 31) == (k % 2 == 0);
                    let ends = if across { ((c[0], 0), (side, c[3])) } else { ((0, c[0]), (c[3], side)) };
                    self.piece(&[ends.0, (c[1], c[2]), ends.1], out);
                }
            }
            _ => return Err(Broken),
        }
        Ok(())
    }

    /// 2 バイトの命令。
    fn math(&mut self, op: usize, out: &mut Vec<Vec<Vec<(i64, i64)>>>) -> Read<()> {
        let yes = |t: bool| if t { 65536 } else { 0 };
        let half_up = |num: i128, den: i128| -> i64 {
            // ⌊num ÷ den ＋ 1/2⌋（割る数は正にする）
            let (num, den) = (num * den.signum(), den.abs());
            let v = (2 * num + den).div_euclid(2 * den);
            i64::try_from(v.clamp(i32::MIN.into(), i32::MAX.into())).expect("32 ビット")
        };
        match op {
            0 => self.done(),
            34..=37 => {
                let v = self.stack.clone();
                let sizes = [7, 13, 9, 11];
                if v.len() != sizes[op - 34] {
                    return Err(Broken);
                }
                let (a, b) = match op {
                    34 => ([(v[0], 0), (v[1], v[2]), (v[3], 0)], [(v[4], 0), (v[5], -v[2]), (v[6], 0)]),
                    35 => ([(v[0], v[1]), (v[2], v[3]), (v[4], v[5])], [(v[6], v[7]), (v[8], v[9]), (v[10], v[11])]),
                    36 => (
                        [(v[0], v[1]), (v[2], v[3]), (v[4], 0)],
                        [(v[5], 0), (v[6], v[7]), (v[8], -(v[1] + v[3] + v[7]))],
                    ),
                    _ => {
                        let dx: i64 = [0, 2, 4, 6, 8].iter().map(|&k| v[k]).sum();
                        let dy: i64 = [1, 3, 5, 7, 9].iter().map(|&k| v[k]).sum();
                        let end = if dx.abs() > dy.abs() { (v[10], -dy) } else { (-dx, v[10]) };
                        ([(v[0], v[1]), (v[2], v[3]), (v[4], v[5])], [(v[6], v[7]), (v[8], v[9]), end])
                    }
                };
                self.piece(&a, out);
                self.piece(&b, out);
                self.done();
            }
            3 | 4 | 10 | 11 | 12 | 15 | 24 => {
                let (b, a) = (self.pop()?, self.pop()?);
                self.push(match op {
                    3 => yes(a != 0 && b != 0),
                    4 => yes(a != 0 || b != 0),
                    10 => a + b,
                    11 => a - b,
                    12 if b == 0 => return Err(Broken),
                    12 => half_up(i128::from(a) * 65536, b.into()),
                    15 => yes(a == b),
                    _ => half_up(i128::from(a) * i128::from(b), 65536),
                })?;
            }
            5 | 9 | 14 | 26 => {
                let a = self.pop()?;
                self.push(match op {
                    5 => yes(a == 0),
                    9 => a.abs(),
                    14 => -a,
                    _ if a < 0 => return Err(Broken),
                    _ => ((a as f64 / 65536.0).sqrt() * 65536.0).round() as i64,
                })?;
            }
            18 => {
                self.pop()?;
            }
            20 | 21 => {
                let i = usize::try_from(self.pop()? >> 16).ok().filter(|&i| i < 32).ok_or(Broken)?;
                if op == 20 {
                    self.store[i] = self.pop()?;
                } else {
                    self.push(self.store[i])?;
                }
            }
            22 => {
                let v: Vec<i64> = (0..4).map(|_| self.pop()).collect::<Read<_>>()?;
                self.push(if v[1] <= v[0] { v[3] } else { v[2] })?;
            }
            23 => self.push(32768)?,
            27 => {
                let a = *self.stack.last().ok_or(Broken)?;
                self.push(a)?;
            }
            28 => {
                let n = self.stack.len();
                if n < 2 {
                    return Err(Broken);
                }
                self.stack.swap(n - 1, n - 2);
            }
            29 => {
                let i = usize::try_from((self.pop()? >> 16).max(0)).expect("0 以上");
                let v = *self.stack.iter().rev().nth(i).ok_or(Broken)?;
                self.push(v)?;
            }
            30 => {
                let (j, n) = (self.pop()? >> 16, self.pop()? >> 16);
                let n = usize::try_from(n).map_err(|_| Broken)?;
                let from = self.stack.len().checked_sub(n).ok_or(Broken)?;
                if n > 0 {
                    let by = usize::try_from(j.rem_euclid(i64::try_from(n).expect("小さい"))).expect("0 以上");
                    self.stack[from..].rotate_right(by);
                }
            }
            _ => return Err(Broken),
        }
        Ok(())
    }
}

/// StandardEncoding の番号から文字列の番号（技術ノート 5176 の付録 B。0 は .notdef）。
static STANDARD: [usize; 256] = {
    let mut t = [0; 256];
    let runs = [
        (32, 95, 1),
        (161, 15, 96),
        (177, 4, 111),
        (182, 8, 115),
        (191, 1, 123),
        (193, 8, 124),
        (202, 2, 132),
        (205, 4, 134),
        (225, 1, 138),
        (227, 1, 139),
        (232, 4, 140),
        (241, 1, 144),
        (245, 1, 145),
        (248, 4, 146),
    ];
    let mut r = 0;
    while r < runs.len() {
        let (code, count, sid) = runs[r];
        let mut k = 0;
        while k < count {
            t[code + k] = sid + k;
            k += 1;
        }
        r += 1;
    }
    t
};
