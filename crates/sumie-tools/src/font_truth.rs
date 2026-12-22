//! `check-fonts --against skrifa`：書体の索引を、skrifa と read-fonts（resvg の下の依存と同じ版。出力だけを使い、コードは読まない）の
//! 読んだ値と照らす。
//!
//! 相手の値に、索引の決め（ADR-222）をここで別に当てて「あるはずの値」を作り、書体ごとに全部を比べる。決めの違いは
//! ここの式に入っているので、違いが 1 つでもあれば、どちらかの読み違い。字の引きと持つ字は、U+0000〜10FFFF の全部の字で比べる。

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use skrifa::charmap::MapVariant;
use skrifa::raw::TableProvider as _;
use skrifa::raw::tables::cmap::CmapSubtable;
use skrifa::{FontRef, GlyphId, MetadataProvider as _, Tag};
use sumie::FontSet;
use sumie::fuzzing::{font_axes, font_face_info, font_glyph, font_names, font_ranges, font_variant};

use crate::inject::face_count;

/// 書体の名前：種類（家・太さまで入った家・PostScript）ごとの、小文字にした名前。
type Names = [BTreeSet<String>; 3];

const NAME_KINDS: [&str; 3] = ["家の名前", "太さまで入った家の名前", "PostScript の名前"];

/// 書体 1 つの照らしの結果。
#[derive(Default)]
struct Found {
    /// 違い（項目と中身）
    bad: Vec<(&'static str, String)>,
    /// 字形を引けた字と、照らした異体字の組の数
    chars: u64,
    variants: u64,
    /// 家の名前と、そのうちの家をまとめる名前（書体の全部を見てから、同じ家の書体の数を照らす）
    families: BTreeSet<String>,
    main: Option<String>,
}

impl Found {
    fn check<T: PartialEq + std::fmt::Debug>(&mut self, what: &'static str, held: T, want: T) {
        if held != want {
            self.bad.push((what, format!("索引 {held:?}・相手 {want:?}")));
        }
    }
}

/// `name` の表から読んだもの。
#[derive(Default)]
struct NameTable {
    names: Names,
    main: Option<String>,
    /// 様式の名前（英語の ID 17 の最初。なければ英語の ID 2 の最初）
    style: String,
}

/// ASCII の大文字だけを小文字にする。
fn lower(s: impl Iterator<Item = char>) -> String {
    s.map(|c| c.to_ascii_lowercase()).collect()
}

fn read_names(font: &FontRef<'_>) -> NameTable {
    let mut out = NameTable::default();
    let Ok(table) = font.name() else { return out };
    // 使う符号化の、読めた名前：番号・英語か・小文字の名前（記録の順）
    let rows: Vec<(u16, bool, String)> = table
        .name_record()
        .iter()
        .filter(|r| matches!((r.platform_id(), r.encoding_id()), (0 | 3, _) | (1, 0)))
        .filter_map(|r| {
            let text = lower(r.string(table.string_data()).ok()?.chars());
            let english = matches!((r.platform_id(), r.language_id()), (3, 0x409) | (0 | 1, 0));
            // 組の崩れた UTF-16 は U+FFFD になって返る
            (!text.is_empty() && !text.contains('\u{fffd}')).then(|| (r.name_id().to_u16(), english, text))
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

/// 形 13 の副表だけの書体の、字と字形の範囲（ほかの読める形があれば `None`。skrifa は形 13 を引かないので、read-fonts の組を使う）。
fn last_resort(font: &FontRef<'_>) -> Option<Vec<(u32, u32, u32)>> {
    let cmap = font.cmap().ok()?;
    let mut groups = None;
    for r in cmap.encoding_records() {
        match r.subtable(cmap.offset_data()) {
            Ok(CmapSubtable::Format13(t)) => {
                let all = t.groups().iter().map(|g| (g.start_char_code(), g.end_char_code(), g.glyph_id()));
                groups = groups.or(Some(all.collect()));
            }
            Ok(
                CmapSubtable::Format0(_)
                | CmapSubtable::Format4(_)
                | CmapSubtable::Format6(_)
                | CmapSubtable::Format12(_),
            ) => return None,
            _ => {}
        }
    }
    groups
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

/// `OS/2`・`head`・`hhea`・`post`・`fvar`・`STAT` の値。
fn check_values(out: &mut Found, set: &FontSet, n: usize, font: &FontRef<'_>, style: &str) -> Result<(), String> {
    let i = font_face_info(set, n).ok_or("索引に書体がない")?;
    let (head, hhea) = (font.head().map_err(|e| e.to_string())?, font.hhea().map_err(|e| e.to_string())?);
    let os2 = font.os2().ok();
    let os2 = os2.as_ref();
    let mac = head.mac_style().bits();
    let selection = os2.map_or(0, |t| t.fs_selection().bits());
    let says = |words: &[&str]| words.iter().any(|w| style.contains(w));

    out.check("em の大きさ", i.upem, head.units_per_em());
    out.check("字形の数", i.glyphs, font.maxp().map_err(|e| e.to_string())?.num_glyphs());
    let weight = match os2.map(|t| t.us_weight_class()) {
        Some(w) => {
            if (10..=1000).contains(&w) {
                w
            } else {
                400
            }
        }
        None => {
            if mac & 1 != 0 {
                700
            } else {
                400
            }
        }
    };
    out.check("太さ", i.weight, weight);
    let stretch = match os2.map(|t| t.us_width_class()) {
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
    out.check("ふつうの名前の印", i.plain, matches!(style, "regular" | "italic"));
    out.check("角度", i.angle, font.post().map_or(0, |t| t.italic_angle().to_bits()));
    let hhea = (i32::from(hhea.ascender().to_i16()), i32::from(hhea.descender().to_i16()));
    let typo = os2.map_or((0, 0), |t| (i32::from(t.s_typo_ascender()), i32::from(t.s_typo_descender())));
    let win = os2.map_or((0, 0), |t| (i32::from(t.us_win_ascent()), i32::from(t.us_win_descent())));
    let height = [hhea, typo, win].into_iter().find(|h| h.0 > 0).unwrap_or((0, 0));
    out.check("高さ", (i.ascent, i.descent), (height.0, height.1.abs()));
    out.check("x の高さ", i.x_height, os2.and_then(|t| t.sx_height()).unwrap_or(0).max(0));
    out.check("大文字の高さ", i.cap_height, os2.and_then(|t| t.s_cap_height()).unwrap_or(0).max(0));
    out.check("STAT", i.stat, font.table_data(Tag::new(b"STAT")).is_some());

    let mut held = Vec::new();
    font_axes(set, n, &mut |tag, range| held.push((tag, range)));
    let (mut axes, mut instances) = (Vec::new(), 0);
    if let Ok(fvar) = font.fvar() {
        for a in fvar.axes().map_err(|e| e.to_string())? {
            let [min, default, max] = [a.min_value(), a.default_value(), a.max_value()].map(|v| v.to_bits());
            let ordered = min <= default && default <= max;
            axes.push((a.axis_tag().to_be_bytes(), if ordered { [min, default, max] } else { [default; 3] }));
        }
        instances = fvar.instances().map_err(|e| e.to_string())?.iter().filter_map(Result::ok).count();
    }
    out.check("軸", held, axes);
    out.check("名前つきの実体の数", i.instances, instances);
    Ok(())
}

/// `last` までの全部の字の字形と、持つ字と、異体字の組。
fn check_chars(out: &mut Found, set: &FontSet, n: usize, font: &FontRef<'_>, last: char) -> Result<(), String> {
    let i = font_face_info(set, n).ok_or("索引に書体がない")?;
    let (map, boxes, drawn) = (font.charmap(), last_resort(font), pictures(font, i.glyphs));
    out.check("どの字にも箱を返す書体か", i.last_resort, boxes.is_some());
    let there = |t: &[u8; 4]| font.table_data(Tag::new(t)).is_some();
    let outlines = there(b"glyf") && there(b"loca") || there(b"CFF ");
    let real = |g: u32| Some(g).filter(|&g| g != 0 && g < u32::from(i.glyphs));
    let want = |c: char| match &boxes {
        Some(b) => b.iter().find(|(lo, hi, _)| (*lo..=*hi).contains(&u32::from(c))).and_then(|b| real(b.2)),
        None => map.map(c).and_then(|g| real(g.to_u32())),
    };
    let mut ranges = Vec::new();
    font_ranges(set, n, &mut |lo, hi| ranges.push((lo, hi)));
    let mut ranges = ranges.into_iter().peekable();
    let (mut glyphs, mut has) = (Vec::new(), Vec::new());
    for c in '\0'..=last {
        let u = u32::from(c);
        let (a, b) = (font_glyph(set, n, c).map(u32::from), want(c));
        out.chars += u64::from(a.is_some());
        if a != b {
            glyphs.push((u, a, b));
        }
        while ranges.peek().is_some_and(|r| r.1 < u) {
            ranges.next();
        }
        let held = ranges.peek().is_some_and(|r| r.0 <= u);
        if held != (outlines && b.is_some_and(|g| !drawn[g as usize])) {
            has.push((u, held));
        }
    }
    let some = |n: usize, list: String| format!("{n} 字：{list}…");
    if !glyphs.is_empty() {
        let list = glyphs.iter().take(4).map(|(c, a, b)| format!("U+{c:04X} 索引 {a:?}・相手 {b:?}、")).collect();
        out.bad.push(("字形", some(glyphs.len(), list)));
    }
    if !has.is_empty() {
        let list = has.iter().take(4).map(|(c, held)| format!("U+{c:04X} 索引 {held}、")).collect();
        out.bad.push(("持つ字", some(has.len(), list)));
    }

    // 異体字：相手の組に出る字と選択子の、全部の掛け合わせ（どちらかだけにある組も拾う）
    let mut pairs = BTreeMap::new();
    for (c, selector, v) in map.variant_mappings() {
        if let (Some(c), Some(s)) = (char::from_u32(c), char::from_u32(selector)) {
            let glyph = match v {
                MapVariant::UseDefault => Some(0),
                MapVariant::Variant(g) => real(g.to_u32()),
            };
            pairs.entry((c, s)).or_insert(glyph);
        }
    }
    out.variants = pairs.len() as u64;
    let chars: BTreeSet<char> = pairs.keys().map(|k| k.0).chain('A'..='C').collect();
    let selectors: BTreeSet<char> = pairs.keys().map(|k| k.1).chain(['\u{fe00}', '\u{fe0f}', '\u{e0100}']).collect();
    let mut wrong = Vec::new();
    for &c in &chars {
        for &s in &selectors {
            let (a, b) = (font_variant(set, n, c, s).map(u32::from), pairs.get(&(c, s)).copied().flatten());
            if a != b {
                wrong.push(format!("U+{:04X} U+{:04X} 索引 {a:?}・相手 {b:?}、", u32::from(c), u32::from(s)));
            }
        }
    }
    if !wrong.is_empty() {
        out.bad.push(("異体字", format!("{} 組：{}…", wrong.len(), wrong[..wrong.len().min(4)].concat())));
    }
    Ok(())
}

/// 集まりの `n` 番目の書体を、同じ書体を相手が読んだものと照らす。
fn check_face(set: &FontSet, n: usize, held: &Names, font: &FontRef<'_>, last: char) -> Result<Found, String> {
    let mut out = Found::default();
    let NameTable { names, main, style } = read_names(font);
    for ((what, held), want) in NAME_KINDS.into_iter().zip(held).zip(&names) {
        out.check(what, held - want, BTreeSet::new());
        out.check(what, BTreeSet::new(), want - held);
    }
    check_values(&mut out, set, n, font, &style)?;
    check_chars(&mut out, set, n, font, last)?;
    let [families, ..] = names;
    (out.families, out.main) = (families, main);
    Ok(out)
}

/// 集まりの書体を全部照らし、違いの一覧（項目と、書体つきの中身）と、照らした字・異体字の組の数を返す。`files` は集まりに渡した順。
/// 字は `last` まで見る（道具は全部。試験は短くする）。
fn compare(
    set: &FontSet,
    files: &[(String, &[u8])],
    jobs: usize,
    last: char,
) -> (Vec<(&'static str, String)>, u64, u64) {
    let count = set.faces().len();
    let mut names: Vec<Names> = vec![Names::default(); count];
    font_names(set, &mut |kind, name, face| {
        names[face as usize][usize::from(kind)].insert(String::from_utf8_lossy(name).into_owned());
    });
    // 書体 1 つ：名前・索引の言う同じ家の書体の数・結果。相手が読めない書体は、それを違いにする
    let one = |n: usize| {
        let Some(i) = font_face_info(set, n) else { return ("？".to_string(), 0, Found::default()) };
        let (name, bytes) = &files[i.source as usize];
        let read = FontRef::from_index(bytes, i.index).map_err(|e| e.to_string());
        let found = read.and_then(|font| check_face(set, n, &names[n], &font, last));
        let failed = |e| Found { bad: vec![("相手が読めない", e)], ..Found::default() };
        (format!("{name}#{}", i.index), i.family, found.unwrap_or_else(failed))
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
    let faces: Vec<_> = results.into_iter().map(|r| r.1).collect();

    let (mut bad, mut chars, mut variants) = (Vec::new(), 0, 0);
    for (id, family, found) in &faces {
        let same = found.main.as_ref().map_or(0, |m| faces.iter().filter(|f| f.2.families.contains(m)).count());
        if *family != same {
            bad.push(("同じ家の書体の数", format!("{id}：索引 {family}・相手 {same}")));
        }
        bad.extend(found.bad.iter().map(|(what, s)| (*what, format!("{id}：{s}"))));
        chars += found.chars;
        variants += found.variants;
    }
    // 索引が飛ばした書体のうち、相手が要る表を全部読めるもの
    let held: BTreeSet<(u32, u32)> =
        (0..count).filter_map(|n| font_face_info(set, n)).map(|i| (i.source, i.index)).collect();
    for ((name, bytes), k) in files.iter().zip(0..) {
        for index in (0..face_count(bytes)).filter(|&index| !held.contains(&(k, index))) {
            let whole = |f: FontRef<'_>| f.head().is_ok() && f.hhea().is_ok() && f.maxp().is_ok() && f.hmtx().is_ok();
            if FontRef::from_index(bytes, index).is_ok_and(whole) {
                bad.push(("飛ばした書体", format!("{name}#{index}")));
            }
        }
    }
    (bad, chars, variants)
}

/// 照らして、項目ごとの数と違いの全部を書き出す。違いがあれば誤り。
pub fn run(set: &FontSet, files: &[PathBuf], bytes: &[&[u8]], jobs: usize) -> Result<(), String> {
    let files: Vec<(String, &[u8])> =
        files.iter().map(|p| p.display().to_string()).zip(bytes.iter().copied()).collect();
    let (bad, chars, variants) = compare(set, &files, jobs, char::MAX);
    let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
    for (what, s) in &bad {
        *kinds.entry(what).or_default() += 1;
        println!("違う（{what}）：{s}");
    }
    println!(
        "skrifa との照らし：書体 {}・字 {chars}・異体字の組 {variants}・違い {} {kinds:?}",
        set.faces().len(),
        bad.len()
    );
    if set.faces().is_empty() {
        return Err("照らす書体が 1 つもない（--fonts を確かめる）".into());
    }
    if bad.is_empty() { Ok(()) } else { Err(format!("skrifa との違い {}", bad.len())) }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use sumie::{FontKey, FontLimits, FontSource};
    use sumie_testkit::font_gen::{
        FontBuilder, NameRecord, Os2, Selector, cmap, cmap6, cmap12, cmap14, collection, english, fvar, name,
        named_font, os2, post, sbix, set_seeds, stat,
    };

    use super::*;

    /// `held` で作った索引を、`read` を相手が読んだものと照らし、違った項目を返す。
    fn differences(held: Vec<u8>, read: &[u8]) -> Vec<&'static str> {
        let source = FontSource { key: FontKey([0; 32]), data: Arc::new(held) };
        let set = FontSet::new(&[source], &FontLimits::DEFAULT, &sumie::Never).unwrap();
        let mut kinds: Vec<_> =
            compare(&set, &[("書体".into(), read)], 2, '\u{ffff}').0.into_iter().map(|b| b.0).collect();
        kinds.dedup();
        kinds
    }

    fn plain() -> FontBuilder {
        named_font("Test Sans", "Regular", 400)
    }

    #[test]
    fn well_formed_fonts_agree() {
        // 頭打ちや壊れで飛ばす書体を入れた種は、相手が読めるので除く
        let skipped = ["collection-too-complex", "collection-half-read"];
        for (what, file) in set_seeds().into_iter().filter(|s| !skipped.contains(&s.0)) {
            assert_eq!(differences(file.clone(), &file), Vec::<&str>::new(), "{what}");
        }
    }

    #[test]
    fn every_item_is_really_compared() {
        let one = 1 << 16;
        let same = || Os2 { x_height: 500, cap_height: 700, ..Os2::default() };
        let font = |v: Os2| plain().table(b"OS/2", os2(&v));
        let names = |records: &[NameRecord]| plain().table(b"name", name(records));
        let chars = |tables: &[_]| plain().table(b"cmap", cmap(tables));
        let axes = |max, instances: &[_]| plain().table(b"fvar", fvar(&[(*b"wght", [one, one, max])], instances));
        let letters = || (3, 1, cmap6(0x41, &[1, 2, 3]));
        let variants = |glyph| {
            let s = Selector { selector: 0xfe00, defaults: vec![(0x41, 0)], glyphs: vec![(0x42, glyph)] };
            chars(&[(0, 5, cmap14(&[s])), letters()])
        };
        let base = [english(1, "Test Sans"), english(2, "Regular"), english(6, "TestSans-Regular")];
        let with = |k: usize, r| {
            let mut all = base.to_vec();
            all[k] = r;
            names(&all)
        };
        let cases: Vec<(&str, FontBuilder, FontBuilder)> = vec![
            ("em の大きさ", plain(), plain().patch(b"head", 18, &2000u16.to_be_bytes())),
            ("高さ", plain(), plain().patch(b"hhea", 4, &801i16.to_be_bytes())),
            ("字形の数", plain(), named_font("Test Sans", "Regular", 400).patch(b"maxp", 4, &5u16.to_be_bytes())),
            ("太さ", plain(), font(Os2 { weight: 500, ..same() })),
            ("幅", plain(), font(Os2 { width: 3, ..same() })),
            ("太字の印", plain(), font(Os2 { selection: 0x60, ..same() })),
            ("傾きの印", plain(), font(Os2 { selection: 0x240, ..same() })),
            ("ふつうの名前の印", plain(), with(1, english(2, "Book"))),
            ("角度", plain(), plain().table(b"post", post(-12 * one))),
            ("x の高さ", plain(), font(Os2 { x_height: 501, ..same() })),
            ("大文字の高さ", plain(), font(Os2 { cap_height: 0, ..same() })),
            ("STAT", plain(), plain().table(b"STAT", stat())),
            ("軸", axes(9 * one, &[]), axes(8 * one, &[])),
            ("名前つきの実体の数", axes(9 * one, &[]), axes(9 * one, &[(256, vec![one])])),
            ("家の名前", plain(), with(0, english(1, "Test Serif"))),
            (
                "太さまで入った家の名前",
                plain(),
                names(&[&base[..], &[english(16, "Test Sans"), english(1, "Test Sans B")]].concat()),
            ),
            ("PostScript の名前", plain(), with(2, english(6, "TestSans"))),
            ("字形", chars(&[letters()]), chars(&[(3, 1, cmap6(0x41, &[1, 3, 2]))])),
            ("持つ字", plain(), plain().table(b"sbix", sbix(4, &[vec![2]]))),
            ("異体字", variants(3), variants(2)),
            ("異体字", variants(3), chars(&[letters()])),
            ("どの字にも箱を返す書体か", plain(), chars(&[(0, 4, cmap12(13, &[[0, 0x10_ffff, 1]]))])),
        ];
        for (what, a, b) in cases {
            let (a, b) = (a.build(), b.build());
            assert!(differences(a.clone(), &b).contains(&what), "{what}");
            assert!(differences(b, &a).contains(&what), "{what}（逆）");
        }
    }

    #[test]
    fn the_whole_set_is_compared() {
        let (sans, serif) = (plain(), named_font("Test Serif", "Regular", 400));
        let (same, other) = (collection(&[sans.clone(), sans.clone()]), collection(&[sans, serif]));
        assert!(differences(same, &other).contains(&"同じ家の書体の数"));
        // 索引が飛ばした書体（頭打ち）を、相手は読める
        let (_, file) = set_seeds().into_iter().find(|s| s.0 == "collection-half-read").unwrap();
        assert_eq!(differences(file.clone(), &file), ["飛ばした書体"]);
    }
}
