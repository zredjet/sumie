//! `check-fonts --against skrifa`：書体の索引を、skrifa と read-fonts（resvg の下の依存と同じ版。出力だけを使い、コードは読まない）の
//! 読んだ値と照らす。
//!
//! - read-fonts の読んだ表の中身に、索引の決め（ADR-222）をここで別に当てて「あるはずの値」を作り、書体ごとに全部を比べる。違いが
//!   1 つでもあれば誤り。字の引きと持つ字は、U+0000〜10FFFF の全部の字で比べる
//! - 字形は、skrifa の `charmap` の答えとも比べる。skrifa は副表の選び方が違い、形 0・6・13 と Mac Roman の副表を引かないので、次の 3 つの
//!   どれかで説明のつく違いは「決めによる違い」として分けて出す：引かない副表を使う書体の「ない」・区切りの重なりか並びの崩れで、
//!   その字の答えが区切りの選び方で分かれる・どの字の答えも、書体の別の 1 つの副表を引いた答えと同じ。つかないものは誤り
//! - 飛ばした書体は、索引の歩の数え方（determinism.md §8.1）をここにも書いて、飛ばすはずの書体と理由を作り、報告の全部と比べる。
//!   頭打ちを超えた書体を持っていても、超えていない書体を飛ばしても誤り
//! - 壊れた表（数の欄が嘘の副表・表が 256 を超える書体など）は、読む範囲が相手と違うので、壊れた書体では違いが出る

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use skrifa::charmap::MapVariant;
use skrifa::raw::TableProvider as _;
use skrifa::raw::tables::cmap::CmapSubtable;
use skrifa::raw::tables::name::{MacRomanMapping, NameRecord};
use skrifa::{FontRef, GlyphId, MetadataProvider as _, Tag};
use sumie::fuzzing::{
    font_axes, font_face_info, font_family, font_glyph, font_has, font_named, font_names, font_ranges, font_variant,
};
use sumie::{FontSet, SkipReason};

const NAME_KINDS: [&str; 3] = ["家の名前", "太さまで入った家の名前", "PostScript の名前"];

/// 登録済みの軸（`FaceInfo::registered` の順）。
const REGISTERED: [&[u8; 4]; 4] = [b"wght", b"wdth", b"slnt", b"ital"];

/// 違い 1 つ（項目と中身）。
type Bad = (&'static str, String);

/// 書体 1 つの照らしの結果。
#[derive(Default)]
struct Found {
    bad: Vec<Bad>,
    /// 決めによる、skrifa との違い（誤りでない）
    note: Option<String>,
    /// 字形を引けた字と、照らした異体字の組の数
    chars: u64,
    variants: u64,
    /// 名前（書体の全部を見てから、集まりの名前の引きと照らす。相手が読めない書体は `None`）
    names: Option<NameTable>,
}

impl Found {
    fn check<T: PartialEq + std::fmt::Debug>(&mut self, what: &'static str, held: T, want: T) {
        if held != want {
            self.bad.push((what, format!("索引 {held:?}・相手 {want:?}")));
        }
    }
}

/// 表のバイト列の `at` にある 16 ビットの数。
fn word(d: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes([*d.get(at)?, *d.get(at + 1)?]))
}

fn number(d: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(d.get(at..at + 4)?.try_into().ok()?))
}

/// 書体の表のバイト列（なければ空）。
fn table<'a>(font: &FontRef<'a>, tag: &[u8; 4]) -> &'a [u8] {
    font.table_data(Tag::new(tag)).map_or(&[], |d| d.as_bytes())
}

/// `name` の表から読んだもの。
#[derive(Default)]
struct NameTable {
    /// 種類（家・太さまで入った家・PostScript）ごとの、小文字にした名前
    names: [BTreeSet<String>; 3],
    /// 家をまとめる名前
    main: Option<String>,
    /// 様式の名前（英語の ID 17 の最初。なければ英語の ID 2 の最初）
    style: String,
}

/// 古い Mac の文字コードの名前のうち、読むもの（符号化・中身の 16 進・名前）。索引の表とは別に、文字コードの対応から作った。
const OLD_MAC: [(u16, &str, &str); 13] = [
    (25, "bbaacec4badacce5", "华文黑体"),
    (25, "bbaacec4b7c2cbce", "华文仿宋"),
    (25, "bbaacec4bfaccce5", "华文楷体"),
    (25, "bbaacec4cbcecce5", "华文宋体"),
    (2, "c4d7b6c22050726f", "儷黑 Pro"),
    (2, "c4d7a7ba2050726f", "儷宋 Pro"),
    (2, "c4abaa47c4d7a4a4b6c2", "蘋果儷中黑"),
    (2, "c4abaa47c4d7b2d3a7ba", "蘋果儷細宋"),
    (3, "b1c3bcadc3bc", "궁서체"),
    (3, "c7cab1e2c3bc", "필기체"),
    (3, "5043b8edc1b6", "PC명조"),
    (3, "c7ecb5e5b6f3c0ce41", "헤드라인A"),
    (5, "f8f2f0f0e4", "רעננה"),
];

/// 使う符号化の、名前の記録 1 つ。
struct NameRow {
    id: u16,
    english: bool,
    /// 続けて並ぶ同じ言語（platform・符号化・言語）の記録に、ID 16 がない
    alone: bool,
    /// `name` に書かれた長さ
    raw: usize,
    /// ASCII だけを小文字にした名前（読めないか、頭打ちより長ければ空）
    text: String,
}

/// 続けて並ぶ、同じ言語（platform・符号化・言語）の記録の数。先頭の記録に付け、ほかは 0。
fn language_runs(font: &FontRef<'_>) -> Vec<usize> {
    let Ok(name) = font.name() else { return Vec::new() };
    let language = |r: &NameRecord| (r.platform_id(), r.encoding_id(), r.language_id());
    let runs = name.name_record().chunk_by(|a, b| language(a) == language(b));
    runs.flat_map(|run| (0..run.len()).map(|k| if k == 0 { run.len() } else { 0 })).collect()
}

/// 名前の記録の全部（使わない符号化か、文字が表の外なら `None`）。
fn name_rows(font: &FontRef<'_>) -> Vec<Option<NameRow>> {
    let Ok(name) = font.name() else { return Vec::new() };
    let language = |r: &NameRecord| (r.platform_id(), r.encoding_id(), r.language_id());
    let runs = name.name_record().chunk_by(|a, b| language(a) == language(b));
    let alone = runs.flat_map(|run| run.iter().map(|_| run.iter().all(|r| r.name_id().to_u16() != 16)));
    let row = |(r, alone): (&NameRecord, bool)| {
        let at = r.string_offset().to_u32() as usize;
        let raw = name.string_data().as_bytes().get(at..at + usize::from(r.length()))?;
        let text = match (r.platform_id(), r.encoding_id()) {
            (0 | 3, _) | (1, 0) if raw.len() > NAME_BYTES => None,
            // 符号化の番号によらず UTF-16BE とみなす。組の崩れたものと半端なバイトは捨てる
            (0 | 3, _) => {
                let units: Option<Vec<u16>> = raw.chunks(2).map(|c| word(c, 0)).collect();
                units.and_then(|u| String::from_utf16(&u).ok())
            }
            (1, 0) => r.string(name.string_data()).ok().map(|s| s.chars().collect()),
            (1, encoding) => {
                let hex: String = raw.iter().map(|b| format!("{b:02x}")).collect();
                Some(OLD_MAC.iter().find(|n| (n.0, n.1) == (encoding, &*hex))?.2.to_owned())
            }
            _ => return None,
        };
        let english = matches!((r.platform_id(), r.language_id()), (3, 0x409) | (0 | 1, 0));
        let text = text.unwrap_or_default().to_ascii_lowercase();
        Some(NameRow { id: r.name_id().to_u16(), english, alone, raw: raw.len(), text })
    };
    name.name_record().iter().zip(alone).map(row).collect()
}

fn read_names(font: &FontRef<'_>) -> NameTable {
    let rows: Vec<NameRow> = name_rows(font).into_iter().flatten().filter(|r| !r.text.is_empty()).collect();
    let of = |id: u16| rows.iter().filter(move |r| r.id == id);
    let first_english = |id: u16| of(id).find(|r| r.english).map(|r| r.text.clone());
    let all = |id: u16| of(id).map(|r| r.text.clone()).collect::<BTreeSet<_>>();
    let family = if of(16).next().is_some() { 16 } else { 1 };
    // 同じ言語に ID 16 のない ID 1 も、家の名前
    let mut families = all(family);
    families.extend(of(1).filter(|r| r.alone).map(|r| r.text.clone()));
    let legacy = &all(1) - &families;
    NameTable {
        names: [families, legacy, all(6)],
        main: first_english(family).or_else(|| of(family).next().map(|r| r.text.clone())),
        style: first_english(17).or_else(|| first_english(2)).unwrap_or_default(),
    }
}

/// 区切りの字形の出し方。
enum Glyphs {
    /// 1 ずつ増える
    Up(u32),
    /// 1 ずつ増え、65,536 で 0 に戻る
    Wrap(u16),
    Same(u32),
    /// `Sub::words` の位置から並ぶ番号に、0 でなければ差を足す
    Words(usize, u16),
}

struct Segment {
    first: u32,
    last: u32,
    glyphs: Glyphs,
}

/// `cmap` の副表 1 つの中身（read-fonts の読んだもの）。
struct Sub {
    form: u16,
    segments: Vec<Segment>,
    words: Vec<u16>,
    /// 使う区切りの数（終わりの字が減る所で止める）
    kept: usize,
    /// 区切りの並びが崩れているか（始めか終わりの字が減る・始めが終わりより後ろ）。引く側の探し方で、答えが分かれる
    messy: bool,
}

impl Sub {
    /// 字を読める形なら読む。
    fn read(t: &CmapSubtable<'_>) -> Option<Sub> {
        let row = |first, last, glyphs| Segment { first, last, glyphs };
        let (form, segments, words): (_, Vec<Segment>, _) = match t {
            CmapSubtable::Format0(t) => {
                let words: Vec<u16> = t.glyph_id_array().iter().map(|&g| g.into()).collect();
                (0, vec![row(0, 255, Glyphs::Words(0, 0))], words)
            }
            CmapSubtable::Format4(t) => {
                let (starts, deltas, offsets) = (t.start_code(), t.id_delta(), t.id_range_offsets());
                let segments = (t.end_code().iter().zip(starts).zip(deltas).zip(offsets).zip(0..))
                    .map(|((((end, start), delta), offset), k)| {
                        let (start, delta) = (start.get(), delta.get() as u16);
                        // 位置は、この位置の欄そのものから数える（`words` は、位置の欄の並びの後ろに字形の並びをつないだもの）
                        let glyphs = match offset.get() {
                            0 => Glyphs::Wrap(start.wrapping_add(delta)),
                            o => Glyphs::Words(k + usize::from(o / 2), delta),
                        };
                        row(start.into(), end.get().into(), glyphs)
                    })
                    .collect();
                (4, segments, offsets.iter().chain(t.glyph_id_array()).map(|w| w.get()).collect())
            }
            CmapSubtable::Format6(t) => {
                let words: Vec<u16> = t.glyph_id_array().iter().map(|w| w.get()).collect();
                let first = u32::from(t.first_code());
                let last = (first + words.len() as u32).checked_sub(1).map(|l| l.min(0xffff));
                (6, last.map(|last| row(first, last, Glyphs::Words(0, 0))).into_iter().collect(), words)
            }
            CmapSubtable::Format12(t) => {
                let up = |g: u32| Glyphs::Up(g);
                let all = t.groups().iter();
                let all = all.map(|g| row(g.start_char_code(), g.end_char_code(), up(g.start_glyph_id())));
                (12, all.collect(), vec![])
            }
            CmapSubtable::Format13(t) => {
                let same = |g: u32| Glyphs::Same(g);
                let all = t.groups().iter().map(|g| row(g.start_char_code(), g.end_char_code(), same(g.glyph_id())));
                (13, all.collect(), vec![])
            }
            _ => return None,
        };
        let falls = segments.windows(2).position(|w| w[1].last < w[0].last);
        let kept = falls.map_or(segments.len(), |k| k + 1);
        let messy = kept < segments.len()
            || segments.iter().any(|s| s.first > s.last)
            || segments.windows(2).any(|w| w[1].first < w[0].first);
        Some(Sub { form, segments, words, kept, messy })
    }

    /// 区切り `s` の符号 `c` の字形の番号（0 はない）。
    fn pick(&self, s: &Segment, c: u32) -> u32 {
        let k = c - s.first;
        match s.glyphs {
            Glyphs::Up(g) => g.checked_add(k).unwrap_or(0),
            Glyphs::Wrap(g) => g.wrapping_add(k as u16).into(),
            Glyphs::Same(g) => g,
            Glyphs::Words(at, delta) => match self.words.get(at + k as usize) {
                None | Some(0) => 0,
                Some(g) => g.wrapping_add(delta).into(),
            },
        }
    }

    /// 決めのとおりに、終わりがその符号以上の最初の区切りだけで引いた字形を、符号の番号で並べたもの（後ろの、受け持つ区切りの
    /// ない分は除く）。
    fn glyphs(&self) -> Vec<u32> {
        let segments = &self.segments[..self.kept];
        let mut out = vec![0; segments.last().map_or(0, |s| s.last.min(0x10_ffff) as usize + 1)];
        let mut floor = 0;
        for s in segments {
            for c in s.first.max(floor)..=s.last.min(0x10_ffff) {
                out[c as usize] = self.pick(s, c);
            }
            floor = s.last.saturating_add(1);
        }
        out
    }

    /// 符号 `c` の答えが区切りの選び方で分かれる（受け持つ区切りが 2 つ以上あるか、並びの崩れた副表の）とき、`g` がその答えの
    /// どれかか。
    fn may_answer(&self, c: u32, g: impl Fn(u32) -> bool) -> bool {
        let mut hits = self.segments.iter().filter(|s| (s.first..=s.last).contains(&c)).peekable();
        let first = hits.next().map(|s| self.pick(s, c));
        (self.messy || hits.peek().is_some())
            && (first.is_some_and(&g) || hits.any(|s| g(self.pick(s, c))) || self.messy && g(0))
    }
}

/// 副表の選びの順（ADR-222 (2)）。
const ORDER: [(u16, u16); 10] = [(3, 10), (0, 6), (0, 4), (3, 1), (0, 3), (0, 2), (0, 1), (0, 0), (3, 0), (1, 0)];

/// 決めのとおりの字の引き。
struct Chars {
    /// 読める副表（platform・encoding と中身。同じ位置の副表は共有する）
    subs: Vec<((u16, u16), Rc<Sub>)>,
    /// 使う副表の番号と、引いた字形（符号の番号で並ぶ）
    main: Option<(usize, Vec<u32>)>,
    /// 記号用の副表の番号と、その字形
    symbol: Option<(usize, Vec<u32>)>,
    /// 字の Mac Roman のバイト（使う副表が Mac Roman のときだけ）
    mac: Option<BTreeMap<u32, u32>>,
    /// 字形の数
    count: u32,
    /// `cmap` の記録の数
    records: usize,
}

impl Chars {
    fn new(font: &FontRef<'_>, count: u16) -> Chars {
        let (mut subs, mut read, mut records) = (Vec::new(), BTreeMap::new(), 0);
        if let Ok(cmap) = font.cmap() {
            records = cmap.encoding_records().len();
            for r in cmap.encoding_records() {
                let sub = read
                    .entry(r.subtable_offset().to_u32())
                    .or_insert_with(|| r.subtable(cmap.offset_data()).ok().and_then(|t| Sub::read(&t)).map(Rc::new));
                subs.extend(sub.clone().map(|s| ((r.platform_id() as u16, r.encoding_id()), s)));
            }
        }
        let find = |id, last| subs.iter().position(|s: &((u16, u16), Rc<Sub>)| s.0 == id && (s.1.form == 13) == last);
        let pick = |last| ORDER.iter().find_map(|&id| find(id, last));
        let main = pick(false).or_else(|| pick(true));
        let read = |k: usize| (k, subs[k].1.glyphs());
        let symbol = find((3, 0), false).map(read);
        let mac = main.filter(|&m| subs[m].0.0 == 1);
        let mac = mac.map(|_| (0..=255u8).map(|b| (u32::from(MacRomanMapping.decode(b)), u32::from(b))).collect());
        let main = main.map(read);
        Chars { subs, main, symbol, mac, count: count.into(), records }
    }

    /// 形 13 だけの書体か。
    fn last_resort(&self) -> bool {
        self.main.as_ref().is_some_and(|m| self.subs[m.0].1.form == 13)
    }

    fn real(&self, g: u32) -> Option<u32> {
        Some(g).filter(|&g| g != 0 && g < self.count)
    }

    /// 符号の番号で並ぶ字形の `c` の字形。
    fn at(&self, glyphs: &[u32], c: u32) -> Option<u32> {
        self.real(*glyphs.get(c as usize)?)
    }

    fn glyph(&self, c: u32) -> Option<u32> {
        let code = self.mac.as_ref().map_or(Some(c), |m| m.get(&c).copied());
        let main = self.main.as_ref().zip(code).and_then(|(m, c)| self.at(&m.1, c));
        main.or_else(|| self.symbol.as_ref().filter(|_| c < 0x100).and_then(|s| self.at(&s.1, 0xf000 + c)))
    }

    /// 字形のありうる字の終わり（これより後ろは「ない」）。
    fn end(&self) -> char {
        let main = self.main.as_ref().map_or(0, |m| m.1.len() as u32);
        let end = if self.mac.is_some() { 0xffff } else { main.max(0xff) };
        char::from_u32(end).unwrap_or(char::MAX)
    }

    /// skrifa の答え（`other`：字の順に全部）との違いを、決めで説明のつくものとつかないものに分ける。
    fn judge(&self, other: &[(char, Option<u32>)]) -> (Vec<String>, Vec<String>) {
        let line = |c: char, a: Option<u32>, b: Option<u32>| format!("U+{:04X} 決め {a:?}・skrifa {b:?}", u32::from(c));
        let main = self.main.as_ref().map(|m| &self.subs[m.0]);
        let unread = main.is_some_and(|((platform, _), s)| *platform == 1 || matches!(s.form, 0 | 6 | 13));
        let (mut decided, mut rest) = (Vec::new(), Vec::new());
        for &(c, b) in other {
            let a = self.glyph(c.into());
            if a == b {
                continue;
            }
            let split = || main.is_some_and(|m| m.1.may_answer(c.into(), |g| self.real(g) == b));
            let list = if unread && b.is_none() || split() { &mut decided } else { &mut rest };
            list.push(line(c, a, b));
        }
        // 残りは、どの字の答えも別の 1 つの副表の答えと同じなら、skrifa がその副表を選んだもの
        let elsewhere = |(k, ((platform, encoding), s)): (usize, &((u16, u16), Rc<Sub>))| {
            if self.main.as_ref().is_some_and(|m| m.0 == k) || *platform == 1 || !matches!(s.form, 4 | 12) {
                return false;
            }
            let glyphs = s.glyphs();
            let same = |c: u32, b| self.at(&glyphs, c) == b || s.may_answer(c, |g| self.real(g) == b);
            let symbol = |c: u32| (*platform, *encoding) == (3, 0) && c < 0x100;
            other.iter().all(|&(c, b)| same(c.into(), b) || symbol(c.into()) && same(0xf000 + u32::from(c), b))
        };
        if !rest.is_empty() && self.subs.iter().enumerate().any(elsewhere) {
            decided.append(&mut rest);
        }
        (decided, rest)
    }
}

/// `sbix` の絵。
struct Pictures {
    /// 組（大きさ）の数
    strikes: usize,
    /// 字形ごとの、どれかの組に絵があるかと、それがわかるまでに見る組の数
    glyphs: Vec<(bool, u64)>,
}

impl Pictures {
    fn new(font: &FontRef<'_>, glyphs: u16) -> Pictures {
        let mut out = Pictures { strikes: 0, glyphs: vec![(false, 0); usize::from(glyphs)] };
        let Ok(sbix) = font.sbix() else { return out };
        for strike in sbix.strikes().iter() {
            out.strikes += 1;
            for (g, (has, seen)) in (0u32..).zip(&mut out.glyphs).filter(|g| !g.1.0) {
                *seen += 1;
                *has = strike.as_ref().is_ok_and(|s| matches!(s.glyph_data(GlyphId::new(g)), Ok(Some(_))));
            }
        }
        out
    }
}

/// 輪郭の表があるか（長さ 0 の表は、ないのと同じ）。
fn has_outlines(font: &FontRef<'_>) -> bool {
    let there = |t: &[u8; 4]| !table(font, t).is_empty();
    there(b"glyf") && there(b"loca") || there(b"CFF ")
}

/// 書体の字形と持つ字の、あるはずの値。
struct Truth {
    chars: Chars,
    pictures: Pictures,
    outlines: bool,
}

impl Truth {
    fn new(font: &FontRef<'_>, glyphs: u16) -> Truth {
        let (chars, pictures) = (Chars::new(font, glyphs), Pictures::new(font, glyphs));
        Truth { chars, pictures, outlines: has_outlines(font) }
    }

    fn has(&self, c: u32) -> bool {
        self.outlines && self.chars.glyph(c).is_some_and(|g| !self.pictures.glyphs[g as usize].0)
    }

    /// 持つ字の範囲（小さい順・重ならない・隣り合わない）。
    fn ranges(&self, last: char) -> Vec<(u32, u32)> {
        let mut out: Vec<(u32, u32)> = Vec::new();
        for c in ('\0'..=last.min(self.chars.end())).map(u32::from).filter(|&c| self.has(c)) {
            match out.last_mut() {
                Some(r) if r.1 + 1 == c => r.1 = c,
                _ => out.push((c, c)),
            }
        }
        out
    }
}

/// 可変の軸の名前と、最小・既定・最大（16.16）。
type Axis = ([u8; 4], [i32; 3]);

/// 可変の軸と、名前つきの実体の数。
fn read_axes(font: &FontRef<'_>) -> (Vec<Axis>, usize) {
    // 軸が 0 か 64 を超えるか、軸の並びが切れていれば、可変でない書体とみなす
    let none = (Vec::new(), 0);
    let Ok(fvar) = font.fvar() else { return none };
    let Ok(axes) = fvar.axes() else { return none };
    if axes.len() != usize::from(fvar.axis_count()) || !(1..=64).contains(&axes.len()) {
        return none;
    }
    let axes: Vec<_> = axes
        .iter()
        .map(|a| {
            let [min, default, max] = [a.min_value(), a.default_value(), a.max_value()].map(|v| v.to_bits());
            let ordered = min <= default && default <= max;
            (a.axis_tag().to_be_bytes(), if ordered { [min, default, max] } else { [default; 3] })
        })
        .collect();
    // 実体は、並びが途中で切れていれば、全部がある分だけ（read-fonts は切れた並びを丸ごと読めないとする）
    let (count, size) = (usize::from(fvar.instance_count()), usize::from(fvar.instance_size()));
    let raw = table(font, b"fvar");
    let from = usize::from(word(raw, 4).unwrap_or(0)) + axes.len() * usize::from(fvar.axis_size());
    let room = raw.len().saturating_sub(from);
    let instances = if size >= axes.len() * 4 + 4 { count.min(room / size) } else { 0 };
    (axes, instances)
}

/// `OS/2`・`head`・`hhea`・`post`・`fvar`・`STAT` の値。
fn check_values(out: &mut Found, set: &FontSet, n: usize, font: &FontRef<'_>) -> Result<(), String> {
    let i = font_face_info(set, n).ok_or("索引に書体がない")?;
    let (head, hhea) = (font.head().map_err(|e| e.to_string())?, font.hhea().map_err(|e| e.to_string())?);
    // read-fonts は、版の言う欄が途中で切れた `OS/2`（古い 68 バイトの表など）を丸ごと読めないとするので、そのときだけバイト列から
    // 欄を読む。切れた後ろの欄は「書いていない」
    let (os2, raw) = (font.os2().ok(), table(font, b"OS/2"));
    let os2 = os2.as_ref();
    let version = word(raw, 0).unwrap_or(0);
    let field = |at: usize| word(raw, at).filter(|_| os2.is_none());
    let weight = os2.map(|t| t.us_weight_class()).or(field(4));
    let width = os2.map(|t| t.us_width_class()).or(field(6));
    let selection = os2.map(|t| t.fs_selection().bits()).or(field(62)).unwrap_or(0);
    let signed = |at| field(at).unwrap_or(0) as i16;
    let typo = os2.map_or((signed(68), signed(70)), |t| (t.s_typo_ascender(), t.s_typo_descender()));
    let unsigned = |at| field(at).unwrap_or(0);
    let win = os2.map_or((unsigned(74), unsigned(76)), |t| (t.us_win_ascent(), t.us_win_descent()));
    let late = |at| if version >= 2 { signed(at) } else { 0 };
    let x_height = os2.map_or(late(86), |t| t.sx_height().unwrap_or(0));
    let cap_height = os2.map_or(late(88), |t| t.s_cap_height().unwrap_or(0));

    let mac = head.mac_style().bits();
    let style = out.names.as_ref().map_or(String::new(), |t| t.style.clone());
    let says = |words: &[&str]| words.iter().any(|w| style.contains(w));
    out.check("em の大きさ", i.upem, head.units_per_em());
    out.check("字形の数", i.glyphs, font.maxp().map_err(|e| e.to_string())?.num_glyphs());
    let weight = match weight {
        Some(w) if (10..=1000).contains(&w) => w,
        None if mac & 1 != 0 => 700,
        _ => 400,
    };
    out.check("太さ", i.weight, weight);
    let stretch = match width {
        Some(1) => 500,
        Some(2) => 625,
        Some(3) => 750,
        Some(4) => 875,
        Some(6) => 1125,
        Some(7) => 1250,
        Some(8) => 1500,
        Some(9) => 2000,
        _ => 1000,
    };
    out.check("幅", i.stretch, stretch);
    out.check("太字の印", i.bold, mac & 1 != 0 || selection & 0x20 != 0 || says(&["bold", "black", "heavy"]));
    out.check("傾きの印", i.sloped, mac & 2 != 0 || selection & 0x201 != 0 || says(&["italic", "oblique", "inclined"]));
    out.check("ふつうの名前の印", i.plain, matches!(&*style, "regular" | "italic"));
    out.check("角度", i.angle, font.post().map_or(0, |t| t.italic_angle().to_bits()));
    let heights = [
        (i32::from(hhea.ascender().to_i16()), i32::from(hhea.descender().to_i16())),
        (typo.0.into(), typo.1.into()),
        (win.0.into(), win.1.into()),
    ];
    let height = heights.into_iter().find(|h| h.0 > 0).unwrap_or((0, 0));
    out.check("高さ", (i.ascent, i.descent), (height.0, height.1.abs()));
    out.check("x の高さ", i.x_height, x_height.max(0));
    out.check("大文字の高さ", i.cap_height, cap_height.max(0));
    out.check("STAT", i.stat, !table(font, b"STAT").is_empty());

    let (axes, instances) = read_axes(font);
    let registered = REGISTERED.map(|t| axes.iter().find(|a| a.0 == *t).map(|a| a.1));
    out.check("索引の軸", (usize::from(i.axes), i.registered), (axes.len(), registered));
    let mut held = Vec::new();
    font_axes(set, n, &mut |tag, range| held.push((tag, range)));
    out.check("軸", held, axes);
    out.check("名前つきの実体の数", i.instances, instances);
    Ok(())
}

/// `last` までの全部の字の字形と、持つ字。`other` は、字の skrifa の答え。
fn check_chars(
    out: &mut Found,
    set: &FontSet,
    n: usize,
    font: &FontRef<'_>,
    other: impl Fn(char) -> Option<u32>,
    last: char,
) -> Result<(), String> {
    let i = font_face_info(set, n).ok_or("索引に書体がない")?;
    let truth = Truth::new(font, i.glyphs);
    let chars = &truth.chars;
    out.check("どの字にも箱を返す書体か", i.last_resort, chars.last_resort());
    let (mut glyphs, mut has, mut answers) = (Vec::new(), Vec::new(), Vec::new());
    for c in '\0'..=last {
        let u = u32::from(c);
        let (held, want) = (font_glyph(set, n, c).map(u32::from), chars.glyph(u));
        out.chars += u64::from(held.is_some());
        if held != want {
            glyphs.push(format!("U+{u:04X} 索引 {held:?}・相手 {want:?}"));
        }
        if font_has(set, n, c) != truth.has(u) {
            has.push(format!("U+{u:04X} 相手 {}", truth.has(u)));
        }
        answers.push((c, other(c).and_then(|g| chars.real(g))));
    }
    let (decided, others) = chars.judge(&answers);
    out.note = (!decided.is_empty()).then(|| some(&decided));
    let (mut held, want) = (Vec::new(), truth.ranges(last));
    // 途中まで見るときだけ、索引の範囲もそこで切る
    let end = if last == char::MAX { u32::MAX } else { last.into() };
    font_ranges(set, n, &mut |lo, hi| held.extend((lo <= end).then_some((lo, hi.min(end)))));
    if let Some(k) = (0..held.len().max(want.len())).find(|&k| held.get(k) != want.get(k)) {
        out.check("持つ字の範囲", held.get(k), want.get(k));
    }
    for (what, list) in [("字形", glyphs), ("字形（skrifa）", others), ("持つ字", has)] {
        if !list.is_empty() {
            out.bad.push((what, some(&list)));
        }
    }
    Ok(())
}

/// 一覧の数と、初めの 4 つ。
fn some(list: &[String]) -> String {
    format!("{} 件：{}", list.len(), list[..list.len().min(4)].join("、"))
}

/// 異体字の組。
fn check_variants(out: &mut Found, set: &FontSet, n: usize, font: &FontRef<'_>) {
    let map = font.charmap();
    let count = font.maxp().map_or(0, |t| t.num_glyphs());
    // 両方の並びにある組は「ふつうの字形」
    let mut pairs = BTreeMap::new();
    for (c, selector, v) in map.variant_mappings() {
        if let (Some(c), Some(s)) = (char::from_u32(c), char::from_u32(selector)) {
            match v {
                MapVariant::UseDefault => _ = pairs.insert((c, s), Some(0)),
                MapVariant::Variant(g) => {
                    _ = pairs.entry((c, s)).or_insert(Some(g.to_u32()).filter(|g| (1..count.into()).contains(g)))
                }
            }
        }
    }
    out.variants = pairs.len() as u64;
    // 引くのは、相手の組に出る字とその前後の字・選択子の、全部の掛け合わせ（索引だけにある組も拾う）
    let near = |c: char| [u32::from(c).wrapping_sub(1), u32::from(c), u32::from(c) + 1];
    let bases = pairs.keys().flat_map(|k| near(k.0)).filter_map(char::from_u32);
    let bases: BTreeSet<char> = bases.chain('A'..='C').collect();
    let selectors: BTreeSet<char> = pairs.keys().map(|k| k.1).chain(['\u{fe00}', '\u{fe0f}', '\u{e0100}']).collect();
    let mut wrong = Vec::new();
    for &c in &bases {
        for &s in &selectors {
            let (a, b) = (font_variant(set, n, c, s).map(u32::from), pairs.get(&(c, s)).copied().flatten());
            if a != b {
                wrong.push(format!("U+{:04X} U+{:04X} 索引 {a:?}・相手 {b:?}", u32::from(c), u32::from(s)));
            }
        }
    }
    // 選択子があると言う副表から、相手が組を 1 つも読めなければ、照らしていない
    let raw = table(font, b"cmap");
    let claims = |at: usize| word(raw, at) == Some(14) && raw.get(at + 6..at + 10).is_some_and(|n| n != [0; 4]);
    let records = font.cmap().map(|t| t.encoding_records().to_vec()).unwrap_or_default();
    let mut claimed = records.iter().filter(|r| (r.platform_id() as u16, r.encoding_id()) == (0, 5));
    if pairs.is_empty() && claimed.any(|r| claims(r.subtable_offset().to_u32() as usize)) {
        wrong.push("相手が組を 1 つも読めない".into());
    }
    if !wrong.is_empty() {
        out.bad.push(("異体字", some(&wrong)));
    }
}

/// 集まりの `n` 番目の書体を、同じ書体を相手が読んだものと照らす。
fn check_face(set: &FontSet, n: usize, font: &FontRef<'_>, last: char) -> Result<Found, String> {
    let mut out = Found { names: Some(read_names(font)), ..Found::default() };
    check_values(&mut out, set, n, font)?;
    let map = font.charmap();
    check_chars(&mut out, set, n, font, |c| map.map(c).map(|g| g.to_u32()), last)?;
    check_variants(&mut out, set, n, font);
    Ok(out)
}

/// 頭打ち（ADR-222 (9)。版に入る定数を、ここにも別に書く）。
const FACE_STEPS: u64 = 1 << 18;
const FILE_STEPS: u64 = 1 << 22;
/// 続いた歩を、先にまとめて払う数
const STEP_CHUNK: usize = 1 << 12;
const FACE_NAMES: usize = 256;
const FILE_NAMES: usize = 4096;
const NAME_BYTES: usize = 1024;
const FILE_NAME_BYTES: usize = 131_072;
const FACE_RANGES: usize = 65_536;
const FILE_RANGES: usize = 524_288;
const COLLECTION_FACES: usize = 256;

/// 超えた頭打ちの名前。
type Limit = &'static str;

/// 1 つのファイルの書体の、頭打ちの勘定。歩を払う順も、途中で飛ばした書体の後ろに残る歩を決めるので、determinism.md §8.1 のとおり。
struct Meter {
    /// 書体とファイルの、残りの歩
    face: u64,
    file: u64,
    /// 持つ書体の、名前の数・名前の長さ・範囲の数の合計
    names: usize,
    text: usize,
    ranges: usize,
    /// 範囲を作った書体の、`cmap` と `sbix` の場所・字形の数・輪郭の有無（同じなら共有する）
    seen: BTreeSet<([usize; 4], u16, bool)>,
    /// 今の書体の範囲の数と、最後の範囲の次の字
    own: usize,
    next: u32,
}

impl Meter {
    fn new() -> Meter {
        Meter { face: 0, file: FILE_STEPS, names: 0, text: 0, ranges: 0, seen: BTreeSet::new(), own: 0, next: 0 }
    }

    /// `n` 歩を 1 度に払う（足りなければ、1 歩も払わない）。
    fn take(&mut self, n: usize) -> Result<(), Limit> {
        let n = n as u64;
        if n > self.face {
            return Err("書体ごとの歩数");
        }
        if n > self.file {
            return Err("ファイルごとの歩数");
        }
        (self.face, self.file) = (self.face - n, self.file - n);
        Ok(())
    }

    /// `n` 歩を 1 歩ずつ払う。
    fn ones(&mut self, n: u64) -> Result<(), Limit> {
        (0..n).try_for_each(|_| self.take(1))
    }

    /// 次の書体を数える。超えたら、歩のほかは足さない。
    fn add(&mut self, font: &FontRef<'_>, glyphs: u16) -> Result<(), Limit> {
        self.face = FACE_STEPS;
        let (names, text) = self.names_of(&name_rows(font), &language_runs(font))?;
        let (names, text) = (self.names + names, self.text + text);
        if names > FILE_NAMES {
            return Err("ファイルごとの名前の数");
        }
        if text > FILE_NAME_BYTES {
            return Err("ファイルごとの名前の長さ");
        }
        self.take(read_axes(font).0.len())?;
        let place =
            |tag| Some(table(font, tag)).filter(|t| !t.is_empty()).map_or([0; 2], |t| [t.as_ptr() as usize, t.len()]);
        let ([a, b], [c, d]) = (place(b"cmap"), place(b"sbix"));
        let of = ([a, b, c, d], glyphs, has_outlines(font));
        if !self.seen.contains(&of) {
            self.own = 0;
            self.cover(&Truth::new(font, glyphs))?;
            self.seen.insert(of);
            self.ranges += self.own;
        }
        (self.names, self.text) = (names, text);
        Ok(())
    }

    /// 書体の名前の数（ID 16 と同じ ID 1 を外したあと）と、長さの合計（外す前。UTF-8）。
    fn names_of(&mut self, rows: &[Option<NameRow>], runs: &[usize]) -> Result<(usize, usize), Limit> {
        // 名前の ID・文字・同じ言語に ID 16 のない ID 1 か
        let mut held: Vec<(u16, &str, bool)> = Vec::new();
        let (mut text, mut styles) = (0, BTreeSet::new());
        for (row, &run) in rows.iter().zip(runs) {
            // 言語の並びの先頭で、並びの全部を 1 度見る
            self.take(1)?;
            self.ones(run as u64)?;
            let Some(r) = row else { continue };
            // 様式の名前は、読めるものが見つかるまでの英語のものだけ
            let used = match r.id {
                1 | 6 | 16 => true,
                2 | 17 => r.english && !styles.contains(&r.id),
                _ => false,
            };
            if !used {
                continue;
            }
            if r.raw > NAME_BYTES {
                return Err("名前の長さ");
            }
            self.take(r.raw / 2)?;
            if r.text.is_empty() {
                continue;
            }
            if matches!(r.id, 2 | 17) {
                styles.insert(r.id);
            } else if let Some(k) = self.known(&held, r.id, &r.text)? {
                held[k].2 |= r.id == 1 && r.alone;
            } else {
                if held.len() >= FACE_NAMES {
                    return Err("書体ごとの名前の数");
                }
                text += r.text.len();
                held.push((r.id, &r.text, r.id == 1 && r.alone));
            }
        }
        // ID 16 と同じ ID 1 を、前に詰めながら外す（残る、同じ言語に ID 16 のない ID 1 は、家の名前になる）
        let (family, mut kept) = (held.iter().any(|h| h.0 == 16), 0);
        for k in 0..held.len() {
            let mut h = held[k];
            if !(h.0 == 1 && family && self.known(&held, 16, h.1)?.is_some()) {
                if h.2 {
                    h.0 = 16;
                }
                held[kept] = h;
                kept += 1;
            }
        }
        Ok((kept, text))
    }

    /// 同じ ID の同じ名前がもうあれば、その位置。
    fn known(&mut self, held: &[(u16, &str, bool)], id: u16, name: &str) -> Result<Option<usize>, Limit> {
        for (k, h) in held.iter().enumerate() {
            let near = h.0 == id && h.1.len() == name.len();
            self.take(if near { name.len() / 64 + 1 } else { 1 })?;
            if near && h.1 == name {
                return Ok(Some(k));
            }
        }
        Ok(None)
    }

    /// `cmap` の区切りと、持つ字の範囲。
    fn cover(&mut self, t: &Truth) -> Result<(), Limit> {
        let chars = &t.chars;
        self.ones(chars.records as u64)?;
        let sub = |m: &(usize, Vec<u32>)| Rc::clone(&chars.subs[m.0].1);
        let (main, symbol) = (chars.main.as_ref().map(sub), chars.symbol.as_ref().map(sub));
        // 区切りを、終わりの字が減る所まで確かめる
        for s in main.iter().chain(&symbol) {
            let mut at = 0;
            while at < s.segments.len() && at <= s.kept {
                let k = (s.segments.len() - at).min(STEP_CHUNK);
                self.take(k)?;
                at += k;
            }
        }
        if !t.outlines {
            return Ok(());
        }
        if let Some(mac) = &chars.mac {
            return mac.keys().try_for_each(|&c| self.take(1).and_then(|()| self.put(t, c)));
        }
        let mut floor = 0;
        if symbol.is_some_and(|s| s.kept != 0) {
            floor = 0x100;
            (0..floor).try_for_each(|c| self.take(1).and_then(|()| self.put(t, c)))?;
        }
        let Some(main) = main else { return Ok(()) };
        for s in &main.segments[..main.kept] {
            self.take(1)?;
            let (first, last) = (s.first.max(floor), s.last.min(0x10_ffff));
            floor = floor.max(s.last.saturating_add(1));
            if first > last {
                continue;
            }
            match s.glyphs {
                // 1 字ずつ引く
                Glyphs::Words(..) => {
                    for from in (first..=last).step_by(STEP_CHUNK) {
                        let to = last.min(from + (STEP_CHUNK as u32 - 1));
                        self.take((to - from) as usize + 1)?;
                        (from..=to).try_for_each(|c| self.put(t, c))?;
                    }
                }
                // どの字も同じ字形なので、絵を見るのは 1 度だけ
                Glyphs::Same(g) => {
                    if let Some(p) = chars.real(g).map(|g| t.pictures.glyphs[g as usize]) {
                        self.ones(p.1)?;
                        (first..=last).filter(|_| !p.0).try_for_each(|c| self.push(c))?;
                    }
                }
                _ => (first..=last).try_for_each(|c| self.put(t, c))?,
            }
        }
        Ok(())
    }

    /// 字 `c` に字形があり、絵がなければ、範囲に足す（`sbix` があれば、字 1 つと見た組 1 つが 1 歩）。
    fn put(&mut self, t: &Truth, c: u32) -> Result<(), Limit> {
        let Some(g) = t.chars.glyph(c) else { return Ok(()) };
        let (drawn, seen) = t.pictures.glyphs[g as usize];
        if t.pictures.strikes > 0 {
            self.ones(1 + seen)?;
        }
        if drawn { Ok(()) } else { self.push(c) }
    }

    /// 範囲に字を足す（サロゲートは除く）。
    fn push(&mut self, c: u32) -> Result<(), Limit> {
        if (0xd800..0xe000).contains(&c) {
            return Ok(());
        }
        if self.own == 0 || self.next != c {
            if self.own >= FACE_RANGES {
                return Err("書体ごとの範囲の数");
            }
            if self.ranges + self.own >= FILE_RANGES {
                return Err("ファイルごとの範囲の数");
            }
            self.own += 1;
        }
        self.next = c + 1;
        Ok(())
    }
}

/// 相手に読ませるバイト列。書体の数の欄が、並びにある数より大きい TTC（途中で切れたもの）は、相手が丸ごと読まないので、欄をある数に
/// 直す（索引は、あるところまで読む）。
fn readable(bytes: &[u8]) -> Cow<'_, [u8]> {
    let have = (bytes.len().saturating_sub(12) / 4) as u32;
    if !bytes.starts_with(b"ttcf") || number(bytes, 8).is_none_or(|n| n <= have) {
        return Cow::Borrowed(bytes);
    }
    let mut fixed = bytes.to_vec();
    fixed[8..12].copy_from_slice(&have.to_be_bytes());
    Cow::Owned(fixed)
}

/// ファイルから飛ばすはずの書体：番号（ファイルごとなら `None`）と理由と、超えた頭打ち。
type Skip = (Option<u32>, SkipReason, Option<Limit>);

/// ファイルの、索引が持つはずの書体の番号と、飛ばすはずの書体（報告の順）。
fn expected(bytes: &[u8]) -> (Vec<u32>, Vec<Skip>) {
    let (mut held, mut skips) = (Vec::new(), Vec::new());
    // ファイルが言う書体の数と、並びにある数
    let (claimed, have) = match (bytes.get(..4), word(bytes, 4), number(bytes, 8)) {
        (Some([0, 1, 0, 0] | b"OTTO" | b"true"), ..) => (1, 1),
        (Some(b"ttcf"), Some(1 | 2), Some(n)) => {
            (n as usize, (n as usize).min(COLLECTION_FACES).min((bytes.len() - 12) / 4))
        }
        _ => return (held, vec![(None, SkipReason::NotAFont, None)]),
    };
    if claimed == 0 {
        skips.push((None, SkipReason::EmptyCollection, None));
    }
    let (mut meter, font) = (Meter::new(), readable(bytes));
    for k in 0..have as u32 {
        match FontRef::from_index(&font, k).ok().and_then(|f| Some((usable(&f)?, f))) {
            None => skips.push((Some(k), SkipReason::BrokenFace, None)),
            Some((glyphs, font)) => match meter.add(&font, glyphs) {
                Ok(()) => held.push(k),
                Err(limit) => skips.push((Some(k), SkipReason::TooComplex, Some(limit))),
            },
        }
    }
    if have < claimed {
        skips.push(if have == COLLECTION_FACES {
            (Some(have as u32), SkipReason::TooManyFaces, Some("書体の数"))
        } else {
            (Some(have as u32), SkipReason::TruncatedCollection, None)
        });
    }
    (held, skips)
}

/// 索引の持つ書体の番号と報告が、あるはずのものと違えば、初めの違い。
fn skip_difference(held: &[u32], report: &[(Option<u32>, SkipReason)], want: &(Vec<u32>, Vec<Skip>)) -> Option<String> {
    let k = (0..report.len().max(want.1.len())).find(|&k| report.get(k).copied() != want.1.get(k).map(|s| (s.0, s.1)));
    if let Some(k) = k {
        return Some(format!("報告の {k} 件目：索引 {:?}・相手 {:?}", report.get(k), want.1.get(k)));
    }
    let k = (0..held.len().max(want.0.len())).find(|&k| held.get(k) != want.0.get(k))?;
    Some(format!("持つ書体の {k} 番目：索引 {:?}・相手 {:?}", held.get(k), want.0.get(k)))
}

/// 要る表（`head`・`maxp`・`hhea`）を相手が読めて、1 em の大きさと字形の数が 0 でなければ、字形の数。
fn usable(font: &FontRef<'_>) -> Option<u16> {
    font.head().ok().filter(|t| t.units_per_em() != 0)?;
    font.hhea().ok()?;
    font.maxp().ok().map(|t| t.num_glyphs()).filter(|&n| n != 0)
}

/// 集まり全体の照らしの結果。
#[derive(Default)]
struct Outcome {
    bad: Vec<Bad>,
    /// skrifa と字形が違う書体（決めによる違い）と、決めのとおりに頭打ちで飛ばした書体
    notes: Vec<String>,
    skipped: Vec<String>,
    chars: u64,
    variants: u64,
}

/// 引く名前：ある名前と、その隣の「ない」はずの名前（1 字長い・1 字短い・空）。
fn asked_names<'a>(names: impl Iterator<Item = &'a str>) -> BTreeSet<String> {
    let mut out = BTreeSet::from([String::new()]);
    for name in names {
        let short = name.char_indices().next_back().map_or("", |(k, _)| &name[..k]);
        out.extend([name.into(), format!("{name}x"), short.into()]);
    }
    out
}

/// 集まりの名前の全部と、その引きと、同じ家の書体。
fn check_names(out: &mut Outcome, set: &FontSet, faces: &[(String, Found)]) {
    type ByName = BTreeMap<(u16, String), Vec<usize>>;
    // 相手が読めない書体は、それだけを違いにして、ここでは除く
    let known = |f: u32| Some(f as usize).filter(|&f| faces[f].1.names.is_some());
    let (mut held, mut want) = (ByName::new(), ByName::new());
    font_names(set, &mut |kind, name, face| {
        let list = held.entry((kind, String::from_utf8_lossy(name).into_owned())).or_default();
        list.extend(known(face));
    });
    held.retain(|_, list| !list.is_empty());
    for (n, (_, found)) in faces.iter().enumerate() {
        for (kind, names) in (0..).zip(found.names.iter().flat_map(|t| &t.names)) {
            for name in names {
                want.entry((kind, name.clone())).or_default().push(n);
            }
        }
    }
    let ids = |list: &[usize]| list.iter().take(4).map(|&n| faces[n].0.as_str()).collect::<Vec<_>>().join("、");
    let mut check = |what, name: &str, a: &[usize], b: &[usize]| {
        if a != b {
            let s = format!("{name}：索引 {} 書体（{}）・相手 {} 書体（{}）", a.len(), ids(a), b.len(), ids(b));
            out.bad.push((what, s));
        }
    };
    let of = |m: &ByName, key: &(u16, String)| m.get(key).cloned().unwrap_or_default();
    let keys: BTreeSet<_> = held.keys().chain(want.keys()).collect();
    for key in &keys {
        check(NAME_KINDS[usize::from(key.0)], &key.1, &of(&held, key), &of(&want, key));
    }
    for name in asked_names(keys.iter().map(|k| &*k.1)) {
        for kind in 0..3 {
            // ASCII の大文字と小文字は同じとみなす
            let mut found = Vec::new();
            font_named(set, kind, name.to_ascii_uppercase().as_bytes(), &mut |f| found.extend(known(f)));
            check("名前の引き", &name, &found, &of(&want, &(kind, name.clone())));
        }
    }
    for (n, (id, found)) in faces.iter().enumerate() {
        let Some(names) = &found.names else { continue };
        let mut held = Vec::new();
        font_family(set, n, &mut |f| held.extend(known(f)));
        let same = names.main.as_ref().and_then(|m| want.get(&(0, m.clone())));
        check("同じ家の書体", id, &held, same.map_or(&[], |s| s));
    }
}

/// `0..count` を `jobs` 本で手分けし、番号の順に返す。
fn parallel<T: Send>(count: usize, jobs: usize, one: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let (next, results) = (AtomicUsize::new(0), Mutex::new(Vec::new()));
    std::thread::scope(|s| {
        for _ in 0..jobs.clamp(1, count.max(1)) {
            s.spawn(|| {
                while let Some(n) = Some(next.fetch_add(1, Ordering::Relaxed)).filter(|&n| n < count) {
                    let r = one(n);
                    results.lock().unwrap_or_else(|e| e.into_inner()).push((n, r));
                }
            });
        }
    });
    let mut results = results.into_inner().unwrap_or_else(|e| e.into_inner());
    results.sort_by_key(|r| r.0);
    results.into_iter().map(|r| r.1).collect()
}

/// 集まりの書体を全部照らす。`files` は集まりに渡した順で、鍵の初めの 4 バイトがその番号（big-endian）。字は `last` まで見る（道具は
/// 全部。試験は短くする）。
fn compare(set: &FontSet, files: &[(String, &[u8])], jobs: usize, last: char) -> Outcome {
    let count = set.faces().len();
    let fonts: Vec<Cow<'_, [u8]>> = files.iter().map(|f| readable(f.1)).collect();
    // 書体 1 つの結果。相手が読めない書体は、それを違いにする
    let one = |n: usize| {
        let failed = |e| Found { bad: vec![("相手が読めない", e)], ..Found::default() };
        let Some(i) = font_face_info(set, n) else {
            return (format!("{n} 番目"), failed("索引に書体がない".into()));
        };
        let (name, bytes) = (&files[i.source as usize].0, &fonts[i.source as usize]);
        let read = FontRef::from_index(bytes, i.index).map_err(|e| e.to_string());
        let found = read.and_then(|font| check_face(set, n, &font, last));
        (format!("{name}#{}", i.index), found.unwrap_or_else(failed))
    };
    let faces: Vec<(String, Found)> = parallel(count, jobs, one);

    let mut out = Outcome::default();
    for (id, found) in &faces {
        out.bad.extend(found.bad.iter().map(|(what, s)| (*what, format!("{id}：{s}"))));
        out.notes.extend(found.note.iter().map(|s| format!("{id}：字形 {s}")));
        out.chars += found.chars;
        out.variants += found.variants;
    }
    check_names(&mut out, set, &faces);

    // 書体の並び：渡したファイルの順・その中の番号の順。公開の口（鍵と番号）も同じ書体を指す
    let places: Vec<(u32, u32)> =
        (0..count).filter_map(|n| font_face_info(set, n)).map(|i| (i.source, i.index)).collect();
    for (n, (id, &(source, index))) in set.faces().iter().zip(&places).enumerate() {
        if (&id.key.0[..4], id.index) != (&source.to_be_bytes()[..], index) || n > 0 && places[n - 1] >= places[n] {
            out.bad.push((
                "書体の並び",
                format!("{n} 番目：公開の口 {:?}#{}・索引 {source}#{index}", &id.key.0[..4], id.index),
            ));
        }
    }
    // 持つ書体と、飛ばした書体の報告
    let (mut held, mut report) = (BTreeMap::<u32, Vec<u32>>::new(), BTreeMap::<u32, Vec<_>>::new());
    for (source, index) in places {
        held.entry(source).or_default().push(index);
    }
    for s in set.report().skipped() {
        let source = u32::from_be_bytes([s.key.0[0], s.key.0[1], s.key.0[2], s.key.0[3]]);
        report.entry(source).or_default().push((s.index, s.reason));
    }
    let wants = parallel(files.len(), jobs, |k| expected(files[k].1));
    for (((name, _), want), k) in files.iter().zip(&wants).zip(0u32..) {
        let (held, report) = (held.remove(&k).unwrap_or_default(), report.remove(&k).unwrap_or_default());
        if let Some(s) = skip_difference(&held, &report, want) {
            out.bad.push(("飛ばした書体", format!("{name}：{s}")));
            continue;
        }
        let over = want.1.iter().filter_map(|&(index, _, limit)| Some((index?, limit?)));
        out.skipped.extend(over.map(|(index, limit)| format!("{name}#{index}：{limit}")));
    }
    if !report.is_empty() {
        out.bad.push(("飛ばした書体", format!("渡していないファイルの報告：{report:?}")));
    }
    out
}

/// 照らして、違いの全部と項目ごとの数を書き出す。違いがあれば誤り。
pub fn run(set: &FontSet, files: &[PathBuf], bytes: &[&[u8]], jobs: usize) -> Result<(), String> {
    let files: Vec<(String, &[u8])> =
        files.iter().map(|p| p.display().to_string()).zip(bytes.iter().copied()).collect();
    report(set.faces().len(), &compare(set, &files, jobs, char::MAX))
}

fn report(faces: usize, out: &Outcome) -> Result<(), String> {
    for s in &out.notes {
        println!("決めによる違い：{s}");
    }
    for s in &out.skipped {
        println!("頭打ちで飛ばした書体：{s}");
    }
    let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
    for (what, s) in &out.bad {
        *kinds.entry(what).or_default() += 1;
        println!("違う（{what}）：{s}");
    }
    println!(
        "skrifa との照らし：書体 {faces}・字 {}・異体字の組 {}・決めによる違い {}・頭打ちで飛ばした書体 {}・違い {} {kinds:?}",
        out.chars,
        out.variants,
        out.notes.len(),
        out.skipped.len(),
        out.bad.len()
    );
    if !out.bad.is_empty() {
        return Err(format!("skrifa との違い {}", out.bad.len()));
    }
    if faces == 0 {
        return Err(format!(
            "照らす書体が 1 つもない（頭打ちで飛ばした書体は {}。--fonts を確かめる）",
            out.skipped.len()
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use sumie::{FontKey, FontLimits, FontSource};
    use sumie_testkit::font_gen::{
        FontBuilder, NameRecord, Os2, Segment4, Selector, cmap, cmap_seeds, cmap4, cmap4_bomb, cmap12, cmap14,
        collection, english, fvar, hostile_fonts, name, named_font, os2, post, sbix, set_seeds, shared_cmap, stat,
        utf16,
    };

    use super::*;

    /// `held` で作った索引を、`read` を相手が読んだものと照らす（字は `last` まで）。
    fn outcome(held: Vec<u8>, read: &[u8], last: char) -> Outcome {
        let source = FontSource { key: FontKey([0; 32]), data: Arc::new(held) };
        let set = FontSet::new(&[source], &FontLimits::DEFAULT, &sumie::Never).unwrap();
        compare(&set, &[("書体".into(), read)], 2, last)
    }

    /// 違った項目（手作りの書体の字は ASCII だけ）。
    fn differences(held: Vec<u8>, read: &[u8]) -> BTreeSet<&'static str> {
        outcome(held, read, '\u{17f}').bad.into_iter().map(|b| b.0).collect()
    }

    fn plain() -> FontBuilder {
        named_font("Test Sans", "Regular", 400)
    }

    fn cut(table: Vec<u8>, len: usize) -> Vec<u8> {
        table[..len].to_vec()
    }

    #[test]
    fn hand_made_fonts_agree() {
        // どの種も違いはない。決めによる違いは、skrifa の引かない形（0・6・13）・記号用の副表・重なった区切り
        let decided = ["form-0-mac", "form-6", "form-12", "form-13", "symbol", "shared-fewer-glyphs"];
        let skipped = ["collection-too-complex", "collection-half-read"];
        for (what, file) in set_seeds().into_iter().chain(cmap_seeds()) {
            // 終わりが U+10FFFF を超える組のある種だけは、終わりまで見る
            let last = if what == "form-12" { char::MAX } else { '\u{ffff}' };
            let out = outcome(file.clone(), &file, last);
            if what == "form-12-count" {
                // 数の欄が嘘の副表：索引はあるところまで読み、read-fonts は丸ごと読まない
                let kinds: Vec<_> = out.bad.iter().map(|b| b.0).collect();
                assert_eq!(kinds, ["持つ字の範囲", "字形", "持つ字"], "{what}");
                continue;
            }
            assert_eq!(out.bad, Vec::<Bad>::new(), "{what}");
            assert_eq!(!out.notes.is_empty(), decided.contains(&what), "{what}：{:?}", out.notes);
            assert_eq!(!out.skipped.is_empty(), skipped.contains(&what), "{what}：{:?}", out.skipped);
        }
    }

    #[test]
    fn every_item_is_really_compared() {
        let one = 1 << 16;
        let same = || Os2 { x_height: 500, cap_height: 700, ..Os2::default() };
        let font = |v: Os2| plain().table(b"OS/2", os2(&v));
        let names = |records: &[NameRecord]| plain().table(b"name", name(records));
        let chars = |tables: &[_]| plain().table(b"cmap", cmap(tables));
        let axes = |axes: &[_], instances: &[_]| plain().table(b"fvar", fvar(axes, instances));
        let wide = |tag, max| (tag, [one, one, max]);
        let letters =
            |last, delta: u16| (3, 1, cmap4(&[Segment4::new(0x41, last, delta), Segment4::new(0xffff, 0xffff, 1)]));
        let (plus, minus) = (0xffc0, 0xffc1);
        let variants = |defaults: &[_], glyph| {
            let s = Selector { selector: 0xfe00, defaults: defaults.to_vec(), glyphs: vec![(0x42, glyph)] };
            chars(&[(0, 5, cmap14(&[s])), letters(0x43, plus)])
        };
        let resort = |glyph| chars(&[(0, 4, cmap12(13, &[[0, 0x10_ffff, glyph]]))]);
        let base = [english(1, "Test Sans"), english(2, "Regular"), english(6, "TestSans-Regular")];
        let with = |k: usize, r| {
            let mut all = base.to_vec();
            all[k] = r;
            names(&all)
        };
        let and = |more: &[NameRecord]| names(&[more, &base[..]].concat());
        // `hhea` の上の高さが 0 で、`OS/2` の typo か win を使う書体
        let flat = |v: Os2| font(v).patch(b"hhea", 4, &0i16.to_be_bytes());
        // `OS/2` のない書体と、`head` の太字の旗
        let bare = |mac: u16| plain().without(b"OS/2").patch(b"head", 44, &mac.to_be_bytes());
        // 途中で切れた `OS/2`（read-fonts は読めない）
        let short = |len, v: Os2| plain().table(b"OS/2", cut(os2(&v), len));
        let cases: Vec<(&str, FontBuilder, FontBuilder)> = vec![
            ("em の大きさ", plain(), plain().patch(b"head", 18, &2000u16.to_be_bytes())),
            ("字形の数", plain(), plain().patch(b"maxp", 4, &5u16.to_be_bytes())),
            ("太さ", plain(), font(Os2 { weight: 500, ..same() })),
            ("太さ", font(Os2 { weight: 5, ..same() }), font(Os2 { weight: 500, ..same() })),
            ("太さ", bare(0), bare(1)),
            ("太さ", short(68, Os2 { version: 0, weight: 700, ..same() }), short(68, same())),
            ("太さ", short(4, same()).patch(b"head", 44, &[0, 1]), short(4, same())),
            ("幅", plain(), font(Os2 { width: 3, ..same() })),
            ("太字の印", plain(), font(Os2 { selection: 0x60, ..same() })),
            ("太字の印", short(64, same()), short(64, Os2 { selection: 0x60, ..same() })),
            ("太字の印", plain(), with(1, english(2, "Extra Black"))),
            ("傾きの印", plain(), font(Os2 { selection: 0x240, ..same() })),
            ("傾きの印", plain(), with(1, english(2, "Inclined"))),
            ("ふつうの名前の印", plain(), with(1, english(2, "Book"))),
            ("角度", plain(), plain().table(b"post", post(-12 * one))),
            ("高さ", plain(), plain().patch(b"hhea", 4, &801i16.to_be_bytes())),
            ("高さ", plain(), plain().patch(b"hhea", 6, &(-201i16).to_be_bytes())),
            ("高さ", flat(same()), flat(Os2 { typo: (751, -250), ..same() })),
            ("高さ", flat(Os2 { typo: (0, 0), ..same() }), flat(Os2 { typo: (0, 0), win: (900, 301), ..same() })),
            ("x の高さ", plain(), font(Os2 { x_height: 501, ..same() })),
            ("大文字の高さ", plain(), font(Os2 { cap_height: 0, ..same() })),
            ("STAT", plain(), plain().table(b"STAT", stat())),
            // 長さ 0 の表は、ないのと同じ
            ("STAT", plain().table(b"STAT", vec![]), plain().table(b"STAT", stat())),
            ("持つ字", plain().table(b"loca", vec![]), plain()),
            ("軸", axes(&[wide(*b"opsz", 9 * one)], &[]), axes(&[wide(*b"opsz", 8 * one)], &[])),
            ("軸", axes(&[(*b"opsz", [9, 5, 9])], &[]), axes(&[(*b"opsz", [9, 6, 9])], &[])),
            ("索引の軸", axes(&[wide(*b"wght", 9 * one)], &[]), axes(&[wide(*b"wdth", 9 * one)], &[])),
            ("索引の軸", axes(&[wide(*b"slnt", 9 * one)], &[]), axes(&[wide(*b"slnt", 8 * one)], &[])),
            ("索引の軸", plain(), axes(&[wide(*b"opsz", 9 * one)], &[])),
            ("索引の軸", axes(&[wide(*b"opsz", one); 65], &[]), axes(&[wide(*b"opsz", one); 64], &[])),
            (
                "名前つきの実体の数",
                axes(&[wide(*b"wght", 9 * one)], &[]),
                axes(&[wide(*b"wght", 9 * one)], &[(256, vec![one])]),
            ),
            ("家の名前", plain(), with(0, english(1, "Test Serif"))),
            // 符号化の番号によらず UTF-16 として読む・組の崩れた名前は捨てる
            ("家の名前", with(0, (3, 3, 0x409, 1, utf16("中文"))), with(0, (3, 3, 0x409, 1, utf16("中国")))),
            ("家の名前", and(&[(3, 1, 0x411, 1, vec![0xd8, 0, 0, 0x41])]), and(&[(3, 1, 0x411, 1, vec![0, 0x42])])),
            (
                "太さまで入った家の名前",
                and(&[english(16, "Test Sans")]),
                and(&[english(16, "Test Sans"), english(1, "Test Sans B")]),
            ),
            ("PostScript の名前", plain(), with(2, english(6, "TestSans"))),
            ("名前の引き", plain(), with(2, english(6, "TestSans"))),
            ("字形", chars(&[letters(0x43, plus)]), chars(&[letters(0x43, minus)])),
            ("字形", resort(1), resort(2)),
            ("字形", chars(&[letters(0x42, plus)]), chars(&[letters(0x43, plus)])),
            ("持つ字", plain(), plain().table(b"sbix", sbix(4, &[vec![2]]))),
            ("持つ字", plain(), plain().without(b"loca")),
            ("持つ字", plain().without(b"glyf"), plain().without(b"glyf").table(b"CFF ", vec![1, 0, 4, 1])),
            ("持つ字の範囲", plain(), chars(&[letters(0x42, plus)])),
            ("異体字", variants(&[], 3), variants(&[], 2)),
            ("異体字", variants(&[(0x41, 0)], 3), variants(&[], 3)),
            ("異体字", variants(&[], 3), chars(&[letters(0x43, plus)])),
            ("どの字にも箱を返す書体か", plain(), resort(1)),
        ];
        for (k, (what, a, b)) in cases.into_iter().enumerate() {
            let (a, b) = (a.build(), b.build());
            assert_eq!(differences(a.clone(), &a), BTreeSet::new(), "{k}：{what}");
            assert_eq!(differences(b.clone(), &b), BTreeSet::new(), "{k}：{what}");
            assert!(differences(a.clone(), &b).contains(&what), "{k}：{what}");
            assert!(differences(b, &a).contains(&what), "{k}：{what}（逆）");
        }
    }

    #[test]
    fn the_whole_set_is_compared() {
        let (sans, serif) = (plain(), named_font("Test Serif", "Regular", 400));
        let pair = |a: &FontBuilder, b: &FontBuilder| collection(&[a.clone(), b.clone()]);
        let (same, other) = (pair(&sans, &sans), pair(&sans, &serif));
        assert!(differences(same, &other).contains("同じ家の書体"));
        assert_eq!(differences(other.clone(), &other), BTreeSet::new());
        // まとめる名前は英語を優先する：先にある日本語の名前だけが違う 2 書体は、同じ家
        let local = |s| {
            let records = [(3, 1, 0x411, 1, utf16(s)), english(1, "Test Sans"), english(6, "TestSans")];
            plain().table(b"name", name(&records))
        };
        let file = pair(&local("ア"), &local("イ"));
        assert_eq!(differences(file.clone(), &file), BTreeSet::new());
        assert!(differences(file, &pair(&sans, &serif)).contains("同じ家の書体"));
        // 相手だけが読める書体・相手が読めない書体
        let broken = pair(&sans, &sans.clone().without(b"head"));
        assert!(differences(broken.clone(), &pair(&sans, &sans)).contains("飛ばした書体"));
        assert_eq!(differences(broken.clone(), &broken), BTreeSet::new());
        assert_eq!(differences(pair(&sans, &sans), &sans.build()), BTreeSet::from(["相手が読めない", "飛ばした書体"]));
        // 要る表の中身が 0 の書体は、どちらも使わない
        let zero = pair(&sans, &sans.clone().patch(b"head", 18, &[0, 0]));
        assert_eq!(differences(zero.clone(), &zero), BTreeSet::new());
        // 書体の数の欄が大きいだけの TTC で、長く回らない
        let mut file = sans.build();
        file[..4].copy_from_slice(b"ttcf");
        file[8..12].copy_from_slice(&u32::MAX.to_be_bytes());
        assert_eq!(outcome(file.clone(), &file, 'z').bad, Vec::<Bad>::new());
    }

    /// `file` の、頭打ちで飛ばした書体（索引と相手が合うことも見る）。
    fn over(file: Vec<u8>) -> Vec<String> {
        let out = outcome(file.clone(), &file, 'z');
        assert_eq!(out.bad, Vec::<Bad>::new());
        out.skipped.iter().map(|s| s.replace("書体#", "#")).collect()
    }

    /// 1 つおきの字だけの組が `n` 個の、形 12 の `cmap`（サロゲートに掛からない所。記録を `more` 個足す）。
    fn dotted(n: u32, more: usize) -> Vec<u8> {
        let groups: Vec<[u32; 3]> = (0..n).map(|k| 0x1_0000 + k * 2).map(|c| [c, c, 1]).collect();
        // 使わない組（platform 9）の記録は、歩だけが増える
        let mut tables = vec![(3, 10, cmap12(12, &groups))];
        tables.extend(vec![(9, 9, cmap12(12, &[])); more]);
        cmap(&tables)
    }

    #[test]
    fn every_limit_is_counted_like_the_index() {
        let names = |id, n: usize, len: usize| {
            let all: Vec<_> = (0..n).map(|k| english(id, &format!("{k:0len$}"))).collect();
            plain().table(b"name", name(&all))
        };
        let none = Vec::<String>::new();
        // 書体ごと：ちょうどは持ち、1 つ超えれば飛ばす
        assert_eq!(over(names(1, 1, 512).build()), none);
        assert_eq!(over(collection(&[names(1, 1, 513), plain()])), ["#0：名前の長さ"]);
        assert_eq!(over(names(1, 256, 4).build()), none);
        assert_eq!(over(collection(&[names(1, 257, 4), plain()])), ["#0：書体ごとの名前の数"]);
        let dots = |n, more| plain().table(b"cmap", dotted(n, more));
        assert_eq!(over(dots(65_536, 0).build()), none);
        assert_eq!(over(collection(&[dots(65_537, 0), plain()])), ["#0：書体ごとの範囲の数"]);
        // 続いた字の組なら、範囲は増えない。歩は 1 組に 2 歩（ちょうどの所を、記録の数で 1 歩ずつ探す）
        let joined = |n: u32, more| {
            let groups: Vec<[u32; 3]> = (0..n).map(|k| [k, k, 1]).collect();
            let mut tables = vec![(3, 10, cmap12(12, &groups))];
            tables.extend(vec![(9, 9, cmap12(12, &[])); more]);
            collection(&[plain().table(b"cmap", cmap(&tables)), plain()])
        };
        let (mut fits, mut less) = (0, 100);
        while fits + 1 < less {
            let more = (fits + less) / 2;
            *(if over(joined(131_035, more)).is_empty() { &mut fits } else { &mut less }) = more;
        }
        assert!(0 < fits && less < 100, "{fits}");
        // 1 つ目が超えたら、同じ `cmap` の 2 つ目も数え直して飛ばす
        assert_eq!(over(shared_cmap(&dots(65_537, 0), &plain())), ["#0：書体ごとの範囲の数", "#1：書体ごとの範囲の数"]);

        // ファイルごと：名前の数（ID 16 と同じ ID 1 は入れない）
        let faces = vec![names(1, 256, 4); 17];
        assert_eq!(over(collection(&faces)), ["#16：ファイルごとの名前の数"]);
        assert_eq!(over(collection(&faces[..16])), none);
        // 名前の長さ（131,072 = 512 × 32 × 8）
        let faces = vec![names(1, 32, 512); 9];
        assert_eq!(over(collection(&faces)), ["#8：ファイルごとの名前の長さ"]);
        // 範囲（524,288 = 65,536 × 8）。超えた書体の後ろも、足りる書体は持つ
        let mut faces = vec![dots(65_536, 0); 8];
        faces.extend([dots(1, 0), plain().table(b"cmap", dotted(0, 0))]);
        assert_eq!(over(collection(&faces)), ["#8：ファイルごとの範囲の数"]);
        // 歩数（2²² = 2¹⁸ × 16）：歩を使い切る 16 書体の後ろは、ふつうの書体でも足りない
        let bomb = plain().table(b"cmap", cmap4_bomb(1)).table(b"sbix", sbix(4, &[vec![], vec![], vec![]]));
        let faces = |n| [vec![bomb.clone(); n], vec![plain()]].concat();
        let out = over(collection(&faces(16)));
        assert_eq!((out.len(), &*out[15], &*out[16]), (17, "#15：書体ごとの歩数", "#16：ファイルごとの歩数"));
        assert_eq!(over(collection(&faces(15))).len(), 15);
        // 書体の数
        assert_eq!(over(collection(&vec![plain(); 258])), ["#256：書体の数"]);
    }

    #[test]
    fn hostile_fonts_are_skipped_like_the_index() {
        // 手間を使い切ろうとする書体（重なった区切り・絵の組・長い名前など）
        let all: BTreeSet<String> = hostile_fonts(4).into_iter().flat_map(|(_, file)| over(file)).collect();
        for limit in ["書体ごとの歩数", "ファイルごとの名前の長さ"] {
            assert!(all.iter().any(|s| s.ends_with(limit)), "{limit}：{all:?}");
        }
        // 飛ばした書体の名前は、ファイルごとの数に入れない
        let many: Vec<NameRecord> = (0..5000).map(|k| english(1, &format!("N{k}"))).collect();
        let file = collection(&[plain(), plain().table(b"name", name(&many)), plain()]);
        assert_eq!(over(file), ["#1：書体ごとの名前の数"]);
    }

    #[test]
    fn skipped_faces_are_compared_both_ways() {
        let long = plain().table(b"name", name(&[english(1, &"x".repeat(513))]));
        let (skipped, normal) = (collection(&[plain(), long]), collection(&[plain(), plain()]));
        // 頭打ちを超えていないのに飛ばした・超えたのに持っている
        assert!(differences(skipped.clone(), &normal).contains("飛ばした書体"));
        assert!(differences(normal.clone(), &skipped).contains("飛ばした書体"));
        // フォントでないもの・書体のない TTC・途中で切れた並びも、報告の全部を比べる
        let empty = collection(&[]);
        let cut = [&b"ttcf"[..], &[0, 1, 0, 0, 0, 0, 0, 5], &[0xff; 8]].concat();
        let broken = plain().without(b"head").build();
        let files = [vec![0; 40], empty, cut, broken, normal.clone()];
        for (a, x) in files.iter().enumerate() {
            for (b, y) in files.iter().enumerate() {
                let out = outcome(x.clone(), y, 'z');
                assert_eq!(out.bad.iter().any(|b| b.0 == "飛ばした書体"), a != b, "{a} {b}：{:?}", out.bad);
            }
        }
        // 書体の数の欄だけが大きい TTC でも、ある書体は照らす
        let mut many = normal.clone();
        many[8..12].copy_from_slice(&u32::MAX.to_be_bytes());
        let bad = outcome(many.clone(), &many, 'z').bad;
        assert!(!bad.iter().any(|b| b.1.starts_with("書体#0：") || b.1.starts_with("書体#1：")), "{bad:?}");
        let want = |held: &[u32], skips: &[Skip]| (held.to_vec(), skips.to_vec());
        let (broken, complex) = (SkipReason::BrokenFace, SkipReason::TooComplex);
        let one = want(&[0, 2], &[(Some(1), broken, None)]);
        let differs = |held: &[u32], report: &[_]| skip_difference(held, report, &one).is_some();
        assert!(!differs(&[0, 2], &[(Some(1), broken)]));
        // 報告にない・理由が違う・持つ書体も報告に載せる・同じ報告が 2 件・持つ番号が違う
        assert!(differs(&[0, 2], &[]));
        assert!(differs(&[0, 2], &[(Some(1), complex)]));
        assert!(differs(&[0, 2], &[(Some(1), broken), (Some(2), complex)]));
        assert!(differs(&[0, 2], &[(Some(1), broken), (Some(1), broken)]));
        assert!(differs(&[0], &[(Some(1), broken)]) && differs(&[0, 1, 2], &[(Some(1), broken)]));
    }

    #[test]
    fn names_that_are_not_there_are_asked() {
        let asked = asked_names(["ab", "a", "中文"].into_iter());
        assert_eq!(asked, ["", "a", "ab", "abx", "ax", "中", "中文", "中文x"].map(String::from).into());
    }

    #[test]
    fn unexplained_answers_of_skrifa_are_differences() {
        let file = plain().build();
        let source = FontSource { key: FontKey([0; 32]), data: Arc::new(file.clone()) };
        let set = FontSet::new(&[source], &FontLimits::DEFAULT, &sumie::Never).unwrap();
        let font = FontRef::new(&file).unwrap();
        let found = |answer: &dyn Fn(char) -> Option<u32>| {
            let mut out = Found::default();
            check_chars(&mut out, &set, 0, &font, answer, 'z').unwrap();
            (out.bad.iter().map(|b| b.0).collect::<Vec<_>>(), out.note.is_some())
        };
        let right = |c: char| font.charmap().map(c).map(|g| g.to_u32());
        assert_eq!(found(&right), (vec![], false));
        assert_eq!(found(&|c| right(c).filter(|_| c != 'B')), (vec!["字形（skrifa）"], false));
    }

    #[test]
    fn variants_next_to_the_known_ones_are_asked() {
        // 「ふつうの字形」の範囲だけが 1 字広い
        let of = |last: u8| {
            let s = Selector { selector: 0xfe00, defaults: vec![(0x4e00, last)], glyphs: vec![] };
            plain()
                .table(b"cmap", cmap(&[(0, 5, cmap14(&[s])), (3, 1, cmap4(&[Segment4::new(0xffff, 0xffff, 1)]))]))
                .build()
        };
        for (a, b) in [(0, 1), (1, 0), (3, 4), (4, 3)] {
            assert_eq!(differences(of(a), &of(b)), BTreeSet::from(["異体字"]), "{a} {b}");
        }
        // 選択子の数の欄だけが 1 つ多い副表：相手は 1 つも読めない
        let mut file = of(1);
        let at = file.windows(2).position(|w| w == [0, 14]).unwrap();
        let at =
            (at..file.len()).find(|&k| file[k..].starts_with(&[0, 14]) && file[k + 6..k + 10] == [0, 0, 0, 1]).unwrap();
        file[at + 9] = 200;
        assert_eq!(differences(file.clone(), &file), BTreeSet::from(["異体字"]));
    }

    #[test]
    fn answers_of_skrifa_are_explained_only_by_the_font() {
        let judge = |file: &FontBuilder, change: &[(char, Option<u32>)]| {
            let file = file.build();
            let chars = Chars::new(&FontRef::new(&file).unwrap(), 4);
            let mut other: Vec<_> = ('\0'..='z').map(|c| (c, chars.glyph(c.into()))).collect();
            for &(c, g) in change {
                other[c as usize].1 = g;
            }
            let (decided, rest) = chars.judge(&other);
            (decided.len(), rest.len())
        };
        let chars = |tables: &[_]| plain().table(b"cmap", cmap(tables));
        let four = |segments: &[(u16, u16, u16)]| {
            let mut all: Vec<_> = segments.iter().map(|s| Segment4::new(s.0, s.1, s.2)).collect();
            all.push(Segment4::new(0xffff, 0xffff, 1));
            cmap4(&all)
        };
        // 字の副表が 1 つで、区切りも重ならない書体では、どの違いも説明がつかない（区切りの端も）
        let simple = plain();
        assert_eq!(judge(&simple, &[]), (0, 0));
        for change in [('A', Some(2)), ('A', None), ('C', None), ('Z', Some(1))] {
            assert_eq!(judge(&simple, &[change]), (0, 1), "{change:?}");
        }
        // 引かない副表（Mac Roman・形 13）の書体の「ない」だけは、決め
        let mac = chars(&[(1, 0, four(&[(0x41, 0x43, 0xffc0)]))]);
        assert_eq!(judge(&mac, &[('A', None), ('B', Some(1))]), (1, 1));
        let resort = chars(&[(0, 4, cmap12(13, &[[0, 0x10_ffff, 1]]))]);
        assert_eq!(judge(&resort, &[('A', None), ('B', Some(2))]), (1, 1));
        // 2 つの区切りが受け持つ字は、どちらかの答えだけ
        let twice = chars(&[(3, 1, four(&[(0x41, 0x42, 0xffc0), (0x42, 0x43, 0xffc1)]))]);
        assert_eq!(judge(&twice, &[('B', Some(3))]), (1, 0));
        assert_eq!(judge(&twice, &[('B', None)]), (0, 1));
        assert_eq!(judge(&twice, &[('A', Some(2))]), (0, 1));
        // 1 つの区切りだけが受け持つ字でも、並びが崩れていれば、引き方で答えが分かれる（入れ子の区切り・始めが終わりより後ろ）
        let nested = chars(&[(3, 1, four(&[(0x50, 0x50, 0xffb1), (0x4f, 0x51, 0xffb2)]))]);
        assert_eq!(judge(&nested, &[('O', Some(1)), ('Q', None)]), (2, 0));
        assert_eq!(judge(&nested, &[('O', Some(3))]), (0, 1));
        let turned = chars(&[(3, 1, four(&[(0x41, 0x42, 0xffc0), (0x70, 0x65, 1), (0x66, 0x67, 0xff9b)]))]);
        assert_eq!(judge(&turned, &[('f', None), ('g', Some(3))]), (1, 1));
        // 並びの崩れた副表では、引けない字も決め
        let falls = chars(&[(3, 10, cmap12(12, &[[0x61, 0x62, 1], [0x41, 0x42, 1]]))]);
        assert_eq!(judge(&falls, &[('a', None), ('A', Some(1)), ('B', Some(3))]), (2, 1));
        // 別の副表は、どの字の答えも合うときだけ（1 字だけ合っても説明にしない）
        let two = chars(&[(3, 10, cmap12(12, &[[0x41, 0x43, 1]])), (3, 1, four(&[(0x41, 0x42, 0xffc1)]))]);
        assert_eq!(judge(&two, &[('A', Some(2)), ('B', Some(3)), ('C', None)]), (3, 0));
        assert_eq!(judge(&two, &[('A', Some(2)), ('C', None)]), (0, 2));
        // Mac Roman の副表は、skrifa が選ばない
        let both = chars(&[(3, 1, four(&[(0x41, 0x43, 0xffc0)])), (1, 0, four(&[(0x41, 0x42, 0xffc0)]))]);
        assert_eq!(judge(&both, &[('C', None)]), (0, 1));
    }

    #[test]
    fn a_difference_ends_in_an_error() {
        let file = plain().build();
        assert_eq!(report(1, &outcome(file.clone(), &file, 'z')), Ok(()));
        assert!(report(1, &outcome(file.clone(), &named_font("Test Sans", "Bold", 700).build(), 'z')).is_err());
        assert!(report(0, &Outcome::default()).unwrap_err().contains("書体が 1 つもない"));
        let bad = Outcome { bad: vec![("字形", String::new())], ..Outcome::default() };
        assert!(report(0, &bad).unwrap_err().contains("違い 1"));
        // 鍵が、渡した順の番号と違う
        let source = FontSource { key: FontKey([1; 32]), data: Arc::new(file.clone()) };
        let set = FontSet::new(&[source], &FontLimits::DEFAULT, &sumie::Never).unwrap();
        let out = compare(&set, &[("書体".into(), &file)], 1, 'z');
        assert_eq!(out.bad.iter().map(|b| b.0).collect::<Vec<_>>(), ["書体の並び"]);
    }
}
