//! `check-fonts --against skrifa`：書体の索引を、skrifa と read-fonts（resvg の下の依存と同じ版。出力だけを使い、コードは読まない）の
//! 読んだ値と照らす。
//!
//! - read-fonts の読んだ表の中身に、索引の決め（ADR-222）をここで別に当てて「あるはずの値」を作り、書体ごとに全部を比べる。違いが
//!   1 つでもあれば誤り。字の引きと持つ字は、U+0000〜10FFFF の全部の字で比べる
//! - 字形は、skrifa の `charmap` の答えとも比べる。skrifa は副表の選び方が違い、形 0・6・13 を引かないので、違いのうち、その書体の
//!   ほかの副表か重なった区切りの答えで説明のつくものは「決めによる違い」として数だけを出す。つかないものは誤り
//! - 版に入る頭打ちで飛ばした書体も「決めによる違い」。数の欄が嘘の副表などの壊れた表は、read-fonts が丸ごと読まず、索引はあるところ
//!   まで読むので、壊れた書体では違いが出る

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use skrifa::charmap::MapVariant;
use skrifa::raw::TableProvider as _;
use skrifa::raw::tables::cmap::CmapSubtable;
use skrifa::raw::tables::name::MacRomanMapping;
use skrifa::{FontRef, GlyphId, MetadataProvider as _, Tag};
use sumie::fuzzing::{
    font_axes, font_face_info, font_family, font_glyph, font_has, font_named, font_names, font_ranges, font_variant,
};
use sumie::{FontSet, SkipReason};

use crate::inject::face_count;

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
    notes: Vec<String>,
    /// 字形を引けた字と、照らした異体字の組の数
    chars: u64,
    variants: u64,
    /// 名前（書体の全部を見てから、集まりの名前の引きと照らす）
    names: NameTable,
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

fn read_names(font: &FontRef<'_>) -> NameTable {
    let mut out = NameTable::default();
    let Ok(name) = font.name() else { return out };
    // 使う符号化の、読めた名前：番号・英語か・ASCII だけを小文字にした名前（記録の順）
    let rows: Vec<(u16, bool, String)> = name
        .name_record()
        .iter()
        .filter_map(|r| {
            let text = match (r.platform_id(), r.encoding_id()) {
                // 符号化の番号によらず UTF-16BE とみなす。組の崩れたものと半端なバイトは捨てる
                (0 | 3, _) => {
                    let at = r.string_offset().to_u32() as usize;
                    let raw = name.string_data().as_bytes().get(at..at + usize::from(r.length()))?;
                    let units: Vec<u16> = raw.chunks(2).map(|c| word(c, 0)).collect::<Option<_>>()?;
                    String::from_utf16(&units).ok()?
                }
                (1, 0) => r.string(name.string_data()).ok()?.chars().collect(),
                _ => return None,
            };
            let english = matches!((r.platform_id(), r.language_id()), (3, 0x409) | (0 | 1, 0));
            (!text.is_empty()).then(|| (r.name_id().to_u16(), english, text.to_ascii_lowercase()))
        })
        .collect();
    let of = |id: u16| rows.iter().filter(move |r| r.0 == id);
    let first_english = |id: u16| of(id).find(|r| r.1).map(|r| r.2.clone());
    let all = |id: u16| of(id).map(|r| r.2.clone()).collect::<BTreeSet<_>>();
    let family = if of(16).next().is_some() { 16 } else { 1 };
    let legacy = if family == 16 { &all(1) - &all(16) } else { BTreeSet::new() };
    out.names = [all(family), legacy, all(6)];
    out.main = first_english(family).or_else(|| of(family).next().map(|r| r.2.clone()));
    out.style = first_english(17).or_else(|| first_english(2)).unwrap_or_default();
    out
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

/// `cmap` の副表 1 つ（read-fonts の読んだ中身）。
struct Sub {
    platform: u16,
    encoding: u16,
    form: u16,
    segments: Vec<Segment>,
    words: Vec<u16>,
}

impl Sub {
    /// 字を読める形の副表のすべて（記録の順）。
    fn all(font: &FontRef<'_>) -> Vec<Sub> {
        let Ok(cmap) = font.cmap() else { return Vec::new() };
        let read = |t: CmapSubtable<'_>| {
            let row = |first, last, glyphs| Segment { first, last, glyphs };
            Some(match t {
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
                    let all = t.groups().iter();
                    let up = |g: u32| Glyphs::Up(g);
                    (
                        12,
                        all.map(|g| row(g.start_char_code(), g.end_char_code(), up(g.start_glyph_id()))).collect(),
                        vec![],
                    )
                }
                CmapSubtable::Format13(t) => {
                    let all = t.groups().iter();
                    let same = |g: u32| Glyphs::Same(g);
                    (13, all.map(|g| row(g.start_char_code(), g.end_char_code(), same(g.glyph_id()))).collect(), vec![])
                }
                _ => return None,
            })
        };
        (cmap.encoding_records().iter())
            .filter_map(|r| {
                let (form, segments, words) = read(r.subtable(cmap.offset_data()).ok()?)?;
                Some(Sub { platform: r.platform_id() as u16, encoding: r.encoding_id(), form, segments, words })
            })
            .collect()
    }

    /// 区切り `s` の字 `c` の字形の番号（0 はない）。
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

    /// 決めのとおりに引いた字形を、符号の番号で並べたもの（後ろの、受け持つ区切りのない分は除く）：終わりが減る所で止め、終わりが
    /// その符号以上の最初の区切りだけで引く。
    fn glyphs(&self) -> Vec<u32> {
        let end = self.segments.iter().map(|s| s.last.min(0x10_ffff) + 1).max().unwrap_or(0);
        let mut out = vec![0; end as usize];
        let mut floor = 0;
        for s in &self.segments {
            if s.last < floor.max(1) - 1 {
                break;
            }
            for c in s.first.max(floor)..=s.last.min(0x10_ffff) {
                out[c as usize] = self.pick(s, c);
            }
            floor = s.last.saturating_add(1);
        }
        out
    }

    /// 符号 `c` を受け持つと言う区切りの、全部の答え（1 つもなければ「ない」）。
    fn answers(&self, c: u32) -> Vec<u32> {
        let all: Vec<u32> =
            self.segments.iter().filter(|s| (s.first..=s.last).contains(&c)).map(|s| self.pick(s, c)).collect();
        if all.is_empty() { vec![0] } else { all }
    }
}

/// 副表の選びの順（ADR-222 (2)）。
const ORDER: [(u16, u16); 10] = [(3, 10), (0, 6), (0, 4), (3, 1), (0, 3), (0, 2), (0, 1), (0, 0), (3, 0), (1, 0)];

/// 決めのとおりの字の引き。
struct Chars {
    subs: Vec<Sub>,
    /// 使う副表の番号と、引いた字形（符号の番号で並ぶ）
    main: Option<(usize, Vec<u32>)>,
    /// 記号用の副表の字形
    symbol: Option<Vec<u32>>,
    /// 字の Mac Roman のバイト（使う副表が Mac Roman のときだけ）
    mac: Option<BTreeMap<u32, u32>>,
    count: u32,
}

impl Chars {
    fn new(font: &FontRef<'_>, count: u16) -> Chars {
        let subs = Sub::all(font);
        let pick = |last: bool| {
            ORDER
                .iter()
                .find_map(|o| subs.iter().position(|s| (s.platform, s.encoding) == *o && (s.form == 13) == last))
        };
        let main = pick(false).or_else(|| pick(true));
        let symbol = subs.iter().find(|s| (s.platform, s.encoding) == (3, 0) && s.form != 13).map(Sub::glyphs);
        let mac = main.filter(|&m| subs[m].platform == 1);
        let mac = mac.map(|_| (0..=255u8).map(|b| (u32::from(MacRomanMapping.decode(b)), u32::from(b))).collect());
        let main = main.map(|m| (m, subs[m].glyphs()));
        Chars { subs, main, symbol, mac, count: count.into() }
    }

    /// 形 13 だけの書体か。
    fn last_resort(&self) -> bool {
        self.main.as_ref().is_some_and(|m| self.subs[m.0].form == 13)
    }

    fn real(&self, g: u32) -> Option<u32> {
        Some(g).filter(|&g| g != 0 && g < self.count)
    }

    fn glyph(&self, c: char) -> Option<u32> {
        let c = u32::from(c);
        let code = self.mac.as_ref().map_or(Some(c), |m| m.get(&c).copied());
        let main = self.main.as_ref().zip(code).and_then(|(m, c)| self.real(*m.1.get(c as usize)?));
        main.or_else(|| {
            self.symbol.as_ref().filter(|_| c < 0x100).and_then(|s| self.real(*s.get(0xf000 + c as usize)?))
        })
    }

    /// skrifa の答え `other` が、決めの違いで説明できるか：引かない形（0・6・13）を使う書体の「ない」か、どれかの副表のどれかの
    /// 区切りの答え。
    fn explains(&self, c: char, other: Option<u32>) -> bool {
        let c = u32::from(c);
        let form = self.main.as_ref().map(|m| self.subs[m.0].form);
        other.is_none() && matches!(form, Some(0 | 6 | 13))
            || self.subs.iter().any(|s| {
                let symbol = c < 0x100 && (s.platform, s.encoding) == (3, 0);
                let shifted = if symbol { s.answers(0xf000 + c) } else { Vec::new() };
                s.answers(c).into_iter().chain(shifted).any(|g| self.real(g) == other)
            })
    }
}

/// 字形ごとの、`sbix` のどれかの大きさに絵があるか。
fn pictures(font: &FontRef<'_>, glyphs: u16) -> Vec<bool> {
    let mut out = vec![false; usize::from(glyphs)];
    let Ok(sbix) = font.sbix() else { return out };
    for strike in sbix.strikes().iter().filter_map(Result::ok) {
        for (g, has) in (0u32..).zip(&mut out) {
            *has = *has || matches!(strike.glyph_data(GlyphId::new(g)), Ok(Some(_)));
        }
    }
    out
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
    let style = out.names.style.clone();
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
    out.check("STAT", i.stat, font.table_data(Tag::new(b"STAT")).is_some());

    let (axes, instances) = read_axes(font);
    let registered = REGISTERED.map(|t| axes.iter().find(|a| a.0 == *t).map(|a| a.1));
    out.check("索引の軸", (usize::from(i.axes), i.registered), (axes.len(), registered));
    let mut held = Vec::new();
    font_axes(set, n, &mut |tag, range| held.push((tag, range)));
    out.check("軸", held, axes);
    out.check("名前つきの実体の数", i.instances, instances);
    Ok(())
}

/// `last` までの全部の字の字形と、持つ字と、異体字の組。
fn check_chars(out: &mut Found, set: &FontSet, n: usize, font: &FontRef<'_>, last: char) -> Result<(), String> {
    let i = font_face_info(set, n).ok_or("索引に書体がない")?;
    let (map, chars, drawn) = (font.charmap(), Chars::new(font, i.glyphs), pictures(font, i.glyphs));
    out.check("どの字にも箱を返す書体か", i.last_resort, chars.last_resort());
    let there = |t: &[u8; 4]| font.table_data(Tag::new(t)).is_some();
    let outlines = there(b"glyf") && there(b"loca") || there(b"CFF ");
    let (mut glyphs, mut has, mut others, mut decided) = (Vec::new(), Vec::new(), Vec::new(), 0u32);
    // 持つはずの字の範囲（小さい順・重ならない・隣り合わない）
    let mut ranges: Vec<(u32, u32)> = Vec::new();
    for c in '\0'..=last {
        let u = u32::from(c);
        let (held, want) = (font_glyph(set, n, c).map(u32::from), chars.glyph(c));
        out.chars += u64::from(held.is_some());
        if held != want {
            glyphs.push(format!("U+{u:04X} 索引 {held:?}・相手 {want:?}"));
        }
        let other = map.map(c).and_then(|g| chars.real(g.to_u32()));
        if other != want {
            if chars.explains(c, other) {
                decided += 1;
            } else {
                others.push(format!("U+{u:04X} 決め {want:?}・skrifa {other:?}"));
            }
        }
        let want = outlines && want.is_some_and(|g| !drawn[g as usize]);
        if font_has(set, n, c) != want {
            has.push(format!("U+{u:04X} 相手 {want}"));
        }
        match ranges.last_mut() {
            Some(r) if want && r.1 + 1 == u => r.1 = u,
            _ if want => ranges.push((u, u)),
            _ => {}
        }
    }
    let mut held = Vec::new();
    let end = u32::from(last);
    font_ranges(set, n, &mut |lo, hi| held.extend((lo <= end).then_some((lo, hi.min(end)))));
    let at = (0..held.len().max(ranges.len())).find(|&k| held.get(k) != ranges.get(k));
    if let Some(k) = at {
        out.check("持つ字の範囲", held.get(k), ranges.get(k));
    }
    if decided > 0 {
        out.notes.push(format!("字形 {decided} 字"));
    }

    // 異体字：相手の組に出る字と選択子の、全部の掛け合わせ（どちらかだけにある組も拾う）。両方の並びにある組は「ふつうの字形」
    let mut pairs = BTreeMap::new();
    for (c, selector, v) in map.variant_mappings() {
        if let (Some(c), Some(s)) = (char::from_u32(c), char::from_u32(selector)) {
            match v {
                MapVariant::UseDefault => _ = pairs.insert((c, s), Some(0)),
                MapVariant::Variant(g) => _ = pairs.entry((c, s)).or_insert(chars.real(g.to_u32())),
            }
        }
    }
    out.variants = pairs.len() as u64;
    let bases: BTreeSet<char> = pairs.keys().map(|k| k.0).chain('A'..='C').collect();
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
    for (what, list) in [("字形", glyphs), ("字形（skrifa）", others), ("持つ字", has), ("異体字", wrong)] {
        if !list.is_empty() {
            out.bad.push((what, format!("{} 件：{}", list.len(), list[..list.len().min(4)].join("、"))));
        }
    }
    Ok(())
}

/// 集まりの `n` 番目の書体を、同じ書体を相手が読んだものと照らす。
fn check_face(set: &FontSet, n: usize, font: &FontRef<'_>, last: char) -> Result<Found, String> {
    let mut out = Found { names: read_names(font), ..Found::default() };
    check_values(&mut out, set, n, font)?;
    check_chars(&mut out, set, n, font, last)?;
    Ok(out)
}

/// 集まり全体の照らしの結果。
#[derive(Default)]
struct Outcome {
    bad: Vec<Bad>,
    notes: Vec<String>,
    chars: u64,
    variants: u64,
}

/// 集まりの名前の全部と、その引きと、同じ家の書体。
fn check_names(out: &mut Outcome, set: &FontSet, faces: &[(String, Found)]) {
    type ByName = BTreeMap<(u16, String), Vec<usize>>;
    let (mut held, mut want) = (ByName::new(), ByName::new());
    font_names(set, &mut |kind, name, face| {
        held.entry((kind, String::from_utf8_lossy(name).into_owned())).or_default().push(face as usize);
    });
    for (n, (_, found)) in faces.iter().enumerate() {
        for (kind, names) in (0..).zip(&found.names.names) {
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
    let keys: BTreeSet<_> = held.keys().chain(want.keys()).collect();
    for key in keys {
        let of = |m: &ByName| m.get(key).cloned().unwrap_or_default();
        check(NAME_KINDS[usize::from(key.0)], &key.1, &of(&held), &of(&want));
        // 引きは ASCII の大文字と小文字を同じとみなす
        let mut found = Vec::new();
        font_named(set, key.0, key.1.to_ascii_uppercase().as_bytes(), &mut |f| found.push(f as usize));
        check("名前の引き", &key.1, &found, &of(&want));
    }
    for (n, (id, found)) in faces.iter().enumerate() {
        let mut held = Vec::new();
        font_family(set, n, &mut |f| held.push(f as usize));
        let same = found.names.main.as_ref().and_then(|m| want.get(&(0, m.clone())));
        check("同じ家の書体", id, &held, same.map_or(&[], |s| s));
    }
}

/// 集まりの書体を全部照らす。`files` は集まりに渡した順で、鍵の初めの 4 バイトがその番号（big-endian）。字は `last` まで見る（道具は
/// 全部。試験は短くする）。
fn compare(set: &FontSet, files: &[(String, &[u8])], jobs: usize, last: char) -> Outcome {
    let count = set.faces().len();
    // 書体 1 つの結果。相手が読めない書体は、それを違いにする
    let one = |n: usize| {
        let failed = |e| Found { bad: vec![("相手が読めない", e)], ..Found::default() };
        let Some(i) = font_face_info(set, n) else {
            return (format!("{n} 番目"), failed("索引に書体がない".into()));
        };
        let (name, bytes) = &files[i.source as usize];
        let read = FontRef::from_index(bytes, i.index).map_err(|e| e.to_string());
        let found = read.and_then(|font| check_face(set, n, &font, last));
        (format!("{name}#{}", i.index), found.unwrap_or_else(failed))
    };
    let (next, results) = (AtomicUsize::new(0), Mutex::new(Vec::new()));
    std::thread::scope(|s| {
        for _ in 0..jobs.max(1) {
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
    let faces: Vec<(String, Found)> = results.into_iter().map(|r| r.1).collect();

    let mut out = Outcome::default();
    for (id, found) in &faces {
        out.bad.extend(found.bad.iter().map(|(what, s)| (*what, format!("{id}：{s}"))));
        out.notes.extend(found.notes.iter().map(|s| format!("{id}：{s}")));
        out.chars += found.chars;
        out.variants += found.variants;
    }
    check_names(&mut out, set, &faces);

    // 索引が飛ばした書体のうち、相手が要る表を全部読めるもの。版に入る頭打ちを超えたと言うものは、決めによる違い
    let held: BTreeSet<(u32, u32)> =
        (0..count).filter_map(|n| font_face_info(set, n)).map(|i| (i.source, i.index)).collect();
    for ((name, bytes), k) in files.iter().zip(0u32..) {
        // TTC の書体の数の欄は信用しない（位置の並びにある分まで）
        let faces = face_count(bytes).min((bytes.len() / 4) as u32);
        for index in (0..faces).filter(|&index| !held.contains(&(k, index))) {
            let whole = |f: FontRef<'_>| f.head().is_ok() && f.hhea().is_ok() && f.maxp().is_ok() && f.hmtx().is_ok();
            if !FontRef::from_index(bytes, index).is_ok_and(whole) {
                continue;
            }
            let reason = set.report().skipped().find(|s| {
                let rest = matches!(s.reason, SkipReason::TooManyFaces | SkipReason::TruncatedCollection);
                s.key.0[..4] == k.to_be_bytes() && s.index.is_none_or(|i| i == index || rest && i <= index)
            });
            let line = format!("{name}#{index}：{:?}", reason.map(|s| s.reason));
            match reason.map(|s| s.reason) {
                Some(SkipReason::TooComplex | SkipReason::TooManyFaces) => {
                    out.notes.push(format!("飛ばした書体：{line}"))
                }
                _ => out.bad.push(("飛ばした書体", line)),
            }
        }
    }
    out
}

/// 照らして、違いの全部と項目ごとの数を書き出す。違いがあれば誤り。
pub fn run(set: &FontSet, files: &[PathBuf], bytes: &[&[u8]], jobs: usize) -> Result<(), String> {
    let files: Vec<(String, &[u8])> =
        files.iter().map(|p| p.display().to_string()).zip(bytes.iter().copied()).collect();
    let out = compare(set, &files, jobs, char::MAX);
    for s in &out.notes {
        println!("決めによる違い：{s}");
    }
    let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
    for (what, s) in &out.bad {
        *kinds.entry(what).or_default() += 1;
        println!("違う（{what}）：{s}");
    }
    println!(
        "skrifa との照らし：書体 {}・字 {}・異体字の組 {}・決めによる違い {}・違い {} {kinds:?}",
        set.faces().len(),
        out.chars,
        out.variants,
        out.notes.len(),
        out.bad.len()
    );
    if set.faces().is_empty() {
        return Err("照らす書体が 1 つもない（--fonts を確かめる）".into());
    }
    if out.bad.is_empty() { Ok(()) } else { Err(format!("skrifa との違い {}", out.bad.len())) }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use sumie::{FontKey, FontLimits, FontSource};
    use sumie_testkit::font_gen::{
        FontBuilder, NameRecord, Os2, Segment4, Selector, cmap, cmap_seeds, cmap4, cmap12, cmap14, collection, english,
        fvar, name, named_font, os2, post, sbix, set_seeds, stat, utf16,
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
        // どの種も違いはない。決めによる違いは、skrifa の引かない形（0・6・13）・記号用の副表・重なった区切りと、頭打ちで飛ばした書体
        let decided = [
            "collection-too-complex",
            "collection-half-read",
            "form-0-mac",
            "form-6",
            "form-12",
            "form-13",
            "symbol",
            "shared-fewer-glyphs",
        ];
        for (what, file) in set_seeds().into_iter().chain(cmap_seeds()) {
            let out = outcome(file.clone(), &file, '\u{ffff}');
            if what == "form-12-count" {
                // 数の欄が嘘の副表：索引はあるところまで読み、read-fonts は丸ごと読まない
                let kinds: Vec<_> = out.bad.iter().map(|b| b.0).collect();
                assert_eq!(kinds, ["持つ字の範囲", "字形", "持つ字"], "{what}");
                continue;
            }
            assert_eq!(out.bad, Vec::<Bad>::new(), "{what}");
            assert_eq!(!out.notes.is_empty(), decided.contains(&what), "{what}：{:?}", out.notes);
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
        assert!(differences(pair(&sans, &sans), &sans.build()).contains("相手が読めない"));
        // 書体の数の欄が大きいだけの TTC で、長く回らない
        let mut file = sans.build();
        file[..4].copy_from_slice(b"ttcf");
        file[8..12].copy_from_slice(&u32::MAX.to_be_bytes());
        assert_eq!(outcome(file.clone(), &file, 'z').bad, Vec::<Bad>::new());
    }

    #[test]
    fn answers_of_skrifa_are_explained_only_by_the_font() {
        // 字の副表が 1 つで、区切りも重ならない書体では、どの違いも説明がつかない
        let file = plain().build();
        let chars = Chars::new(&FontRef::new(&file).unwrap(), 4);
        assert_eq!(chars.glyph('A'), Some(1));
        assert!(chars.explains('A', Some(1)));
        assert!(!chars.explains('A', Some(2)) && !chars.explains('A', None) && !chars.explains('Z', Some(1)));
    }
}
